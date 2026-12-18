<!--
  The viewer of one source: its state and the layout of the toolbar, the view panels, the time
  bar, and beside them the legends, the probe and the time course. Each selected variable has a
  panel of its own (a PanelModel: its colormap, range, what its canvas shows and its time course);
  the panels share the camera, the time, the probe and the pinned points, the slide under the mesh
  and the lines over it. What draws a panel is the source's: a result on a mesh (a result/4 store
  or a live run) through the mesh renderers (MeshView, MeshView3d; mesh-shell.ts: frames through
  one loader, at most 4 requests in flight, which every panel uses; each canvas always ends on the
  time the slider shows; the slide of `slide`, a URL, shown when the result lies in its frame), a
  result/5 store of the voxel engine through the one voxel engine of the page (VoxelView;
  voxel-shell.ts: its atlas of `budget` MiB). A 3D result is shown on a slice (`slice`, as the URL
  holds it: `z:150`), which the slice bar moves: every panel shows the same plane, the probe and
  new pins are points of it, and the pinned points are 3D points (`x,y,z`). Or in the 3D view
  (`view`: `3d`), the slice bar's switch away: every panel shows the result in 3D under one orbit
  camera (`cam`), cut by the plane of the slice (`clip` on or off, `side` the side kept), in the
  mode `mode` (a mesh: `cutaway`, `iso`, the iso-surfaces of each panel's variable at its levels,
  `iso`, iso.ts, or `volume`; a voxel store: `volume` or `iso`); the probe and new pins are the
  points of the surface under the pointer (of a voxel store's volume with none there, where the
  ray enters its grid). A point is pinned only on the result: on its mesh, or within the box of a
  voxel store's grid (pins.ts `pointOnSource`). The time of `time` (s, as the URL holds it:
  `900`) is the output time nearest it, shown once it is written; without one a mesh opens at
  its first time, a voxel store where its first image shows the most. Playback is one for both
  kinds (shell-playback.ts), at the session's speed and loop. A result with a perfusion offers its
  steady pressure as a variable (the same at every time: the time bar does not change it), and the
  probe shows the perfusion at its point; a result with fixed properties offers each as a variable
  the same way (properties.ts). A result with vessel trees shows them in the 3D view as tubes (the
  trees shown, `trees`, and their opacity, `vop`: vessels.ts), and the probe the tree and radius
  of the tube under the pointer. A voxel store's Lines bar draws the iso-lines of its pressure on
  a slice (`plines`), the flow of its velocity (each panel's flow lines, `flines`, and the arrows
  on a slice, `arrows` at `aop`), and its vessel trees in 3D, each panel's as tubes or lines
  (`vstyle`) coloured by their lumen or tree (`vcolour`). A mesh's tags and a voxel store's (its
  tags image: the walls and the outer cut of a lobule, the terminals' beads of a bead run) are
  outlined in the colours of their names (style.ts `tagColour`), each switched in the Lines bar
  (a voxel store's on a slice and the cutaway's faces), the shown ones in the tag legend; a voxel
  store without tags lists its vessel trees shown there in 3D instead, which its Vessel trees
  group filters.
-->
<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, toRef, watch } from 'vue'
import type { RequestFetch } from '../source/index-fetch'
import type { ResultSource, RunRecord, Totals } from '../source/types'
import { updatesFor, type Updates } from '../source/updates'
import { formatSlice, onPlane, sliceFromUrl, AXIS_NAMES, type SlicePlane } from '../slice/plane'
import { corners, fitOrbit, formatOrbit, parseOrbit, type Orbit } from '../gpu3d/orbit'
import type { Mode3d } from '../gpu3d/renderer3d'
import { CameraLink } from './camera'
import ColorLegend from './ColorLegend.vue'
import {
  DEFAULT_ISO,
  formatIso,
  isoLevels,
  parseIso,
  autoLevels,
  hasAuto,
  uniformSpan,
  type IsoSlot,
} from './iso'
import { errorSentence, groupNotices, told } from './notices'
import {
  displayUnits,
  distinctDigits,
  fileTitle,
  formatNumber,
  formatPosition,
  formatQuantity,
  formatTime,
  readable,
  timeUnit,
} from './format'
import { flowAt } from './flow'
import FlowLegend from './FlowLegend.vue'
import { ARROW_OPACITY } from './flow-view'
import { niceLevels } from '../flow/pressure-levels'
import { flowLegends, voxelFlowLegends } from './flow-arrows'
import { isAbort } from './frames'
import { panelGrid } from './layout'
import { meshPlayback, meshTags, useMeshShell } from './mesh-shell'
import { placementOf } from './properties'
import RunAbout from './RunAbout.vue'
import TotalsPlot from './TotalsPlot.vue'
import { totalsUpTo } from './totals'
import MeshView from './MeshView.vue'
import MeshView3d from './MeshView3d.vue'
import { OrbitLink } from './orbit-link'
import { COURSE_MS, type Panel } from './panel'
import {
  addPin,
  formatPins,
  groundOf,
  NO_SURFACE,
  offNote,
  pinKey,
  pinsFromUrl,
  pointOnMesh,
  pointOnSource,
  otherDimension,
  removePin,
  tooMany,
  type Pin,
  type Point,
} from './pins'
import { formatTimeParam, parseTime, snapTime } from './playback'
import ProbeReadout from './ProbeReadout.vue'
import { useSession } from './session'
import { animationFrames, usePlayback } from './shell-playback'
import SliceBar from './SliceBar.vue'
import { throttle, throttleGroup } from './throttle'
import TimeBar from './TimeBar.vue'
import TimeCourse from './TimeCourse.vue'
import ToolBar from './ToolBar.vue'
import type {
  CourseSeries,
  LayerOption,
  PanelModel,
  ProbeRow,
  ShellState,
  ViewerStatus,
} from './types'
import { formatVars, parseVars, selectionOf } from './vars'
import PanelSettings from './PanelSettings.vue'
import { NO_TAGS, tagInUrl, usePanelSettings, type PanelParamName } from './panel-view'
import type { SettingsOff, SettingsOffer, SettingsValue } from './view-settings'
import { useViewParam } from './view-param'
import { vesselView, type VesselStyle } from './vessels'
import { treeColour, treeLabel } from '../gpu3d/tubes'
import { tagColour } from '../gpu/style'
import {
  parseClip,
  parseSide,
  boxCentre,
  camNote,
  keptBox,
  scene3d,
  type Picked,
  type Side,
  type View,
} from './view3d'
import { createVoxelPanel, isSteadyKey, voxelDrawnKey, type VoxelPanel } from './voxel-panel'
import {
  parseBudget,
  PRESSURE_IMAGE,
  PRESSURE_LEVELS,
  useVoxelShell,
  type VoxelLines,
} from './voxel-shell'
import { scaleOf } from './range'
import { defaultTime } from '../../voxel/ui/ranges'
import type { VoxelPick } from '../../voxel/gpu/pick-pass'
import { treeMask } from '../../voxel/gpu/vessel-pass'
import { VELOCITY_IMAGES } from '../../voxel/render/engine'
import { probeAtNewTime, voxelPickTold, type Probe3d } from './probe3d'
import VoxelView from './VoxelView.vue'
import { vectorLayers, vectorsAt } from './voxel-flow'

/** What a panel's vectors draw at the time shown, and what they have to say. */
type VectorState = ReturnType<typeof vectorsAt>

const props = defineProps<{
  source: ResultSource
  /** The GPU atlas's budget of a voxel store's panels, MiB (`512`); else 256. */
  budget?: string | undefined
  /** The URL of the slide pyramid (OME-Zarr) to draw under the mesh. */
  slide?: string | undefined
  /** The variables to show, as the URL holds them (`S,protein`); else the first. */
  vars?: string | undefined
  /** The points to pin, as the URL holds them (`x1,y1;x2,y2`, um; `x1,y1,z1;...` in 3D). */
  pins?: string | undefined
  /** The slice of a 3D result, as the URL holds it (`z:150`, um); else z at mid-height. */
  slice?: string | undefined
  /** The time shown, s, as the URL holds it (`900`): the nearest output time; else the first. */
  time?: string | undefined
  /** The panels' view of a 3D result: `3d`, else the 2D slice (`3d;2d`: each panel's). */
  view?: string | undefined
  /** The panels' mode of the 3D view: `cutaway`, `iso` or `volume` (`cutaway;volume`). */
  mode?: string | undefined
  /** The orbit camera of the 3D view (orbit.ts `formatOrbit`); else the default view. */
  cam?: string | undefined
  /** The clip of the 3D view by the slice's plane: `on` (else) or `off`. */
  clip?: string | undefined
  /** The side of the plane the clip keeps: `below` (else) or `above`. */
  side?: string | undefined
  /** The levels of the iso-surfaces of each panel (iso.ts: `1.5,,off;,,`); else the default. */
  iso?: string | undefined
  /** The panels' perfusion (flow-view.ts): `plines=1;0`, `arrows=1`; `aop=0.5` is the viewer's. */
  plines?: string | undefined
  arrows?: string | undefined
  aop?: string | undefined
  /** The panels' vectors (`velocity;`, in the panels' order); else none. */
  vectors?: string | undefined
  /** The vessel trees shown in the 3D view (`A,V`; `none`); else all. */
  trees?: string | undefined
  /** The opacity of the vessel trees, 0 to 1; else 1. */
  vop?: string | undefined
  /** The whole vessel trees (`1`), else cut by the mesh's box. */
  wtrees?: string | undefined
  /** The panels' edges (`1;0`) and tag outlines (`wall;none`); else a panel's own default. */
  edges?: string | undefined
  tags?: string | undefined
  /** The panels' flow lines (`1;;1`, in the panels' order). */
  flines?: string | undefined
  /** How each panel draws its vessels (`tubes;off;lines`) and colours them (`;tree`). */
  vstyle?: string | undefined
  vcolour?: string | undefined
  /**
   * `1`: playback starts by itself once two output times are written, unless the reader asks for
   * reduced motion; else the viewer opens paused.
   */
  autoplay?: string | undefined
}>()
const emit = defineEmits<{
  status: [status: ViewerStatus]
  error: [message: string]
  /** The store was made again under a new generation: the source to show from now on. */
  reopen: [source: ResultSource]
  /** The user changed the variables shown: as the URL holds them. */
  vars: [vars: string]
  /** The user changed the pinned points: as the URL holds them. */
  pins: [pins: string]
  /** The user moved the slice: as the URL holds it. */
  slice: [slice: string]
  /** The user moved the time (or paused): as the URL holds it, s. */
  time: [time: string]
  /**
   * The user chose the view, the mode, the clip or its side, or moved the camera: as the URL
   * holds them (`cam` empty: the default view).
   */
  view: [view: string]
  mode: [mode: string]
  cam: [cam: string]
  clip: [clip: string]
  side: [side: string]
  /** The user set the levels of the iso-surfaces: as `iso` takes them (empty: the default). */
  iso: [iso: string]
  /** The user switched the pressure lines or the flow arrows, or set the arrows' opacity. */
  plines: [plines: string]
  arrows: [arrows: string]
  aop: [aop: string]
  vectors: [value: string]
  /** The user chose the vessel trees shown or their opacity: as `trees` and `vop` take them. */
  trees: [trees: string]
  vop: [vop: string]
  wtrees: [wtrees: string]
  /** The user chose a panel's edges or tag outlines, as those take them. */
  edges: [edges: string]
  tags: [tags: string]
  /** The user chose a panel's flow lines or how it draws its vessels, as those take them. */
  flines: [flines: string]
  vstyle: [vstyle: string]
  vcolour: [vcolour: string]
}>()

const source = props.source
/** The source of a result on a mesh, or of a voxel store: the other is none. */
const meshSource = source.kind === 'voxel' ? undefined : source
const voxelSource = source.kind === 'voxel' ? source : undefined
/** The root attributes of a result on a mesh, as of the last refresh. */
const meshMeta = shallowRef(meshSource?.meta)
const written = ref(source.written())
const unit = timeUnit(source.times)
const dimension = source.dimension

// the slice of a 3D result: from the URL, clamped to its box; moved by the slice bar
const box = dimension === 3 ? source.box : undefined
const plane = shallowRef<SlicePlane | undefined>(box ? sliceFromUrl(props.slice, box) : undefined)
/** The slice as the URL holds it; empty in 2D. */
const sliceText = computed(() => (plane.value ? formatSlice(plane.value) : ''))
watch(
  () => props.slice,
  (text) => {
    if (!box || (text ?? '') === sliceText.value) return
    plane.value = sliceFromUrl(text, box)
  },
)
/** The slice bar moved the plane: reported; a new axis fits every panel to its extent. */
function moveSlice(next: SlicePlane): void {
  const axis = plane.value?.axis
  plane.value = next
  if (next.axis !== axis) camera.fit()
  emit('slice', sliceText.value)
}
// a slice clamped, or given as none, leaves the address as the view shows it
if (box && props.slice !== undefined && sliceText.value !== props.slice) {
  emit('slice', sliceText.value)
}

// the 3D view of a 3D result: the clip and its side and the camera, shared by every panel; each
// panel's own view and mode are of its settings (panel-view.ts)
type Param3d = 'cam' | 'clip' | 'side' | 'iso' | 'trees' | 'vop' | 'wtrees' | 'aop' | PanelParamName
const clip = ref(parseClip(props.clip).value)
const side = ref<Side>(parseSide(props.side).value)
/**
 * What the URL gave that the view does not know, by parameter: said (in either view) until the
 * user chooses that one again.
 */
const urlNotes = ref<Partial<Record<Param3d, string>>>({})
/** `name` of the URL said as `note` (none: nothing to say). */
function noteOf(name: Param3d, note: string): void {
  const others = Object.fromEntries(
    Object.entries(urlNotes.value).filter(([key]) => key !== name),
  ) as Partial<Record<Param3d, string>>
  urlNotes.value = note ? { ...others, [name]: note } : others
}
/** The kept part of the result's box. */
const kept = () =>
  box && plane.value ? keptBox(box, plane.value, clip.value, side.value) : undefined
/**
 * The default view of the 3D view at `aspect`: of a mesh, fitted to the geometry of its kept
 * part (mesh-shell.ts); of a voxel store, to the kept part of its grid's box.
 */
function defaultView(aspect: number): Orbit {
  const b = kept() ?? source.box
  if (meshShell) return meshShell.defaultView(b, aspect)
  return fitOrbit(boxCentre(b), corners(b).flat(), aspect)
}
const orbit = box ? new OrbitLink(defaultView, parseOrbit(props.cam, box)) : undefined
/** What the renderers of the 3D view tell about their picture (Renderer3d.notices), by panel. */
const notice3d = ref<Record<string, readonly string[]>>({})
/** Whether the panel of `key` shows the 3D view: its own, of a 3D result. */
const is3dOf = (key: string) => settings.view.of(key) === '3d' && !!plane.value
/** The mode of the panel of `key` in the 3D view. */
const modeOf = (key: string) => settings.mode.of(key)
/** Some panel shows the 3D view: the parts of the 3D view are there (the orbit, the tubes). */
const any3d = computed(() => !!plane.value && panelKeys().some((key) => is3dOf(key)))
/** Every panel shows the 3D view (the controls of the 3D view alone, the fit of the orbit). */
const all3d = computed(() => !!plane.value && settings.view.common() === '3d')

/** The controls of the perfusion: of a result with one, in the 2D and the 3D view alike. */
const flowShown = meshSource
  ? meshSource.flow !== undefined
  : VELOCITY_IMAGES.every((name) => source.layers().some((l) => l.key === `flow:${name}`))
/**
 * The pressure lines' control: of a result with a perfusion; of a voxel store with its pressure,
 * also of a run before the velocities were stored.
 */
const pressureShown = meshSource
  ? flowShown
  : source.layers().some((l) => l.key === `flow:${PRESSURE_IMAGE}`)
/** Reports a choice of the view, of the whole viewer or of a panel, as the address holds it. */
function report(name: Param3d, text: string): void {
  ;(emit as (event: Param3d, value: string) => void)(name, text)
}
// the vessel trees of the 3D view: those shown and their opacity, in the address (a voxel store's:
// the names of its trees, read with its metadata)
const vesselTrees = meshSource
  ? (meshSource.vessels?.trees ?? [])
  : voxelSource?.meta.vessels
    ? (voxelSource.meta.trees ?? [])
    : []
const vessels = vesselView(
  vesselTrees,
  () => ({ trees: props.trees, vop: props.vop, wtrees: props.wtrees }),
  report,
  noteOf,
)
/** How the vessels may be drawn: a mesh's as tubes or none, a voxel store's as lines besides. */
const vesselStyles: readonly VesselStyle[] =
  vesselTrees.length === 0 ? [] : voxelSource ? ['tubes', 'lines', 'off'] : ['tubes', 'off']
/** The trees of the tool bar: each with its name and swatch. */
const treeChoices = vesselTrees.map((name) => {
  const [r, g, b] = treeColour(name, vesselTrees)
  return { name, label: treeLabel(name), colour: `rgb(${String(r)}, ${String(g)}, ${String(b)})` }
})
/**
 * The tags of a voxel store (its tags image's), in its order (bit k is the k-th): outlined in the
 * colours of their names as a mesh's tags (style.ts `tagColour`), each on at first, as a mesh's
 * walls are.
 */
const voxelTagNames = voxelSource?.meta.tags?.names ?? []
const voxelTagColours = voxelTagNames.map(
  (name) => [...tagColour(name, voxelTagNames)] as [number, number, number],
)
/** The tags of the result: those outlined, those outlined at first, and the colour of each. */
const meshTagging = meshSource ? meshTags(meshSource) : undefined
const tagNames = meshTagging?.names ?? voxelTagNames
/** The tags a panel outlines where the address names none: a mesh's walls, a store's every tag. */
const tagsAtFirst = meshTagging?.shown ?? voxelTagNames
const swatch = (name: string) =>
  meshTagging?.swatch(name) ?? `rgb(${tagColour(name, voxelTagNames).join(' ')})`
/**
 * The voxel store's tags of `kind`, a bit each: those which are boundaries of the field on its
 * outside (a vein's wall) and on its inside (the outer cut), outlined where it ends.
 */
const voxelTagsOf = (kind: 'boundary_outside' | 'boundary_inside'): number =>
  (voxelSource?.meta.tags?.kinds ?? []).reduce(
    (mask, of, k) => (of === kind ? mask | (1 << k) : mask),
    0,
  )
const voxelTagOutside = voxelTagsOf('boundary_outside')
const voxelTagInside = voxelTagsOf('boundary_inside')
if (box) {
  // what is not a clip, a side or a camera leaves the address as the view shows it, and a note
  const parsed = [
    ['clip', props.clip, parseClip(props.clip)],
    ['side', props.side, parseSide(props.side)],
  ] as const
  for (const [name, given, { value, note }] of parsed) {
    const shown = typeof value === 'boolean' ? (value ? 'on' : 'off') : value
    if (given !== undefined && given !== shown) report(name, shown)
    noteOf(name, note)
  }
  if (props.cam !== undefined && !orbit?.current) {
    report('cam', '')
    if (props.cam) noteOf('cam', camNote(props.cam))
  }
}
// the host's choices: shown, not reported back (the host knows them); what the view reported
// itself comes back as it shows it, which changes nothing (nor its note)
watch(
  () => props.clip,
  (text) => {
    if (text === (clip.value ? 'on' : 'off')) return
    const { value, note } = parseClip(text)
    clip.value = value
    if (box) noteOf('clip', note)
  },
)
watch(
  () => props.side,
  (text) => {
    if (text === side.value) return
    const { value, note } = parseSide(text)
    side.value = value
    if (box) noteOf('side', note)
  },
)
/**
 * The camera as the address holds it: the host's (none for one which is none), or the last
 * reported.
 */
let camText = parseOrbit(props.cam, box) ? (props.cam ?? '') : ''
watch(
  () => props.cam,
  (text) => {
    if (!orbit || (text ?? '') === camText) return
    camText = text ?? ''
    const o = parseOrbit(text, box)
    if (o) orbit.set(o)
    else orbit.reset()
    noteOf('cam', o || !text ? '' : camNote(text))
  },
)
/** The camera moved: reported a few times a second at most, the default view as none. */
const reportCam = throttle(() => {
  const o = orbit?.current
  const text = !o || orbit.fitted ? '' : formatOrbit(o)
  if (text === camText) return
  camText = text
  noteOf('cam', '')
  emit('cam', text)
}, 250)
// the default view fitted the part the clip kept: once the clip moves, it is a view of its own,
// which the address keeps and a resize leaves as it is
watch([plane, clip, side], () => {
  if (!orbit?.fitted || !orbit.current) return
  orbit.unfit()
  reportCam()
})
const viewPanels = ref<HTMLDivElement>()
const offOrbit = orbit?.on((o) => {
  // the orbit the panels are to show, for the tests and a curious reader: no render of the shell
  if (viewPanels.value) viewPanels.value.dataset.cam = formatOrbit(o)
  reportCam()
})
onMounted(() => {
  const o = orbit?.current
  if (o && viewPanels.value) viewPanels.value.dataset.cam = formatOrbit(o)
})
/** A panel changed its view: what was read under the pointer, and said of its picture, is over. */
function viewChanged(): void {
  hover.value = undefined
  hoverPanel.value = undefined
  probe3d.value = undefined
  if (meshShell) meshShell.sliceSlots.value = undefined
  notice3d.value = {}
}
/** The panel of `key` shows `next` (every panel without one: the control of the slice bar). */
function chooseView(next: View, key?: string): void {
  if (next === (key === undefined ? settings.view.common() : settings.view.of(key))) return
  viewChanged()
  if (key === undefined) settings.view.setAll(next)
  else settings.view.set(key, next)
}
/**
 * The panel of `key` shows the mode `next` (every panel without one). The iso mode opens on the
 * levels the panel holds, which are its own default ones but for those the user entered.
 */
function chooseMode(next: Mode3d, key?: string): void {
  if (key === undefined) settings.mode.setAll(next)
  else settings.mode.set(key, next)
}
function chooseClip(next: boolean): void {
  clip.value = next
  noteOf('clip', '')
  report('clip', next ? 'on' : 'off')
}
function chooseSide(next: Side): void {
  side.value = next
  noteOf('side', '')
  report('side', next)
}
/** The fit of the tool bar: every panel's whole result, the default view of the 3D panels. */
function fitView(): void {
  if (any3d.value) orbit?.reset()
  if (!all3d.value) camera.fit()
}
/**
 * What a panel shows besides its values, as it reports it once drawn: the slice (`z:150`), or in
 * the 3D view the clip (`3d:z:150:below`).
 */
function sceneOf(key: string): string {
  const at = plane.value
  return at && is3dOf(key) ? scene3d(at, clip.value, side.value) : sliceText.value
}

// the variables: fields, cell values, the steady pressure of a perfusion, the fixed properties;
// a voxel store's images
const layers = computed<LayerOption[]>(() => source.layers())
/** The keys of the variables shown, a panel each, in their order. */
const selected = ref<string[]>(selectionOf(props.vars, layers.value))
watch(
  () => props.vars,
  (text) => {
    const keys = parseVars(text, layers.value)
    if (keys.length > 0 && keys.join() !== selected.value.join()) selected.value = keys
  },
)
watch(selected, (keys) => {
  emit('vars', formatVars(keys, layers.value))
})
// names the store does not have leave the address as they left the view
if (props.vars !== undefined && formatVars(selected.value, layers.value) !== props.vars) {
  emit('vars', formatVars(selected.value, layers.value))
}

/** The keys of the panels, in their order. */
const panelKeys = () => selected.value.filter(hasPanel)

// what the panels share; looping is the session's (it stays for the next store)
const session = useSession()
/** The vector layers a voxel store offers, by key: of its images, whatever times are written. */
const vectorKeys = voxelSource
  ? vectorLayers(voxelSource.meta, source.times.length).map((v) => v.key)
  : []
/**
 * Each panel's own settings, as the address holds them (panel-view.ts): its view and mode, its
 * edges and tag outlines, its pressure lines, flow arrows and flow lines, its vectors and its
 * vessels. A result which does not draw one of them ignores it, as the address does.
 */
const settings = usePanelSettings({
  given: () => ({
    view: box ? props.view : undefined,
    mode: box ? props.mode : undefined,
    edges: props.edges,
    ...(tagNames.length > 0 ? { tags: props.tags } : {}),
    ...(pressureShown ? { plines: props.plines } : {}),
    ...(flowShown ? { arrows: props.arrows, flines: props.flines } : {}),
    ...(vectorKeys.length > 0 ? { vectors: props.vectors } : {}),
    ...(vesselTrees.length > 0 ? { vstyle: props.vstyle, vcolour: props.vcolour } : {}),
  }),
  keys: panelKeys,
  report,
  note: noteOf,
  tags: { names: tagNames, shown: tagsAtFirst },
  vectors: vectorKeys,
  vesselStyles,
  // a mesh's edges are on at first, a voxel store's off: a grid to look at close up
  edges: voxelSource ? session.voxelEdges : session.edges,
})
/** The arrows' opacity, one for every panel. */
const aop = useViewParam(
  ARROW_OPACITY,
  () => (flowShown ? props.aop : undefined),
  (text) => {
    report('aop', text)
  },
  (said) => {
    noteOf('aop', said)
  },
)
const t = ref(0)
// the time of `time`: the output time nearest it (the run's nearest end outside it), shown once
// it is written; until then the last written one, as a growing run reaches it. A move of the
// time by the user, or playback, ends the wait.
/** The index of the output time asked for and not written yet. */
let wanted: number | undefined
/**
 * The view is at the newest output time, newer ones came, and the first picture is not drawn
 * yet: the view follows once it is, so that the first picture shows (a frame given up for a newer
 * one is never drawn, and a run which writes faster than the first frame draws would show none).
 */
let behind = false
/** Shows the time of `text` (s), as far as it is written. */
function askTime(text: string | undefined): void {
  const seconds = parseTime(text)
  const index = seconds === undefined ? undefined : snapTime(source.times, seconds)
  // a time snapped, or one which is no time, leaves the address as the view shows it
  const shown = index === undefined ? '' : formatTimeParam(source.times[index] ?? 0)
  if (text !== undefined && shown !== text) emit('time', shown)
  wanted = index
  reachTime()
}
/** The time asked for, or the last written before it; done once it is written. */
function reachTime(): void {
  if (wanted === undefined) return
  t.value = Math.min(wanted, Math.max(written.value - 1, 0))
  if (wanted < written.value) wanted = undefined
}
/** The time shown as the URL holds it, s. */
const timeText = () => formatTimeParam(source.times[t.value] ?? 0)
/** The user moved the time: shown and reported. */
function moveTime(next: number): void {
  wanted = undefined
  behind = false
  t.value = next
  if (!playing.value) emit('time', timeText())
}
const opacity = ref(1)
/**
 * The edges of the panel of `key`: a mesh's, or a voxel store's voxels' at the level drawn. The
 * session keeps what the panels were last set to together, for the store which opens next.
 */
const edgesOf = (key: string) => settings.edges.of(key) === '1'
/** No tree at all, one array for every panel which draws none: a new one would draw again. */
const NO_TREES: readonly string[] = []
/** The vessel trees the panel of `key` draws: none where its vessels are off. */
const treesOf = (key: string): readonly string[] =>
  settings.vstyle.of(key) === 'off' ? NO_TREES : vessels.shown.value
/** The user set the edges of the panel of `key` (every panel without one, kept in the session). */
function chooseEdges(on: boolean, key?: string): void {
  if (key === undefined) {
    session[voxelSource ? 'voxelEdges' : 'edges'] = on
    settings.edges.setAll(on ? '1' : '0')
  } else settings.edges.set(key, on ? '1' : '0')
}
const playing = ref(false)
// playing ends the wait for a time asked for; pausing reports the time playback stopped at
watch(playing, (on) => {
  if (on) wanted = undefined
  else emit('time', timeText())
})
askTime(props.time)
// a voxel store whose URL names no time: where its first image shows the most (a dose's agent is
// nowhere at the first time); a mesh's first time
if (voxelSource && parseTime(props.time) === undefined && selected.value[0] !== undefined) {
  const image = voxelSource.imageOf(selected.value[0])
  t.value = Math.min(defaultTime(voxelSource.meta, image), Math.max(written.value - 1, 0))
}
watch(
  () => props.time,
  (text) => {
    if ((text ?? '') !== timeText()) askTime(text)
  },
)
const loop = toRef(session, 'loop')
const speed = toRef(session, 'speed')
const camera = new CameraLink()
/** A load of the store's values failed (cleared by the next which succeeds). */
const frameError = ref('')
/** Looking for new times failed (cleared by the next refresh which succeeds). */
const refreshError = ref('')
/** What every panel shares, whatever draws it. */
const shared: ShellState = {
  t,
  plane,
  is3d: is3dOf,
  mode: modeOf,
  clip,
  side,
  camera,
  orbit,
  playing,
}

// the probe and the pinned points: one for all panels. The probe is a point of the canvas (of
// the slice's plane in 3D), its 3D point that on the plane.
const hover = shallowRef<[number, number]>()
/** The panel the pointer is over in the 2D view: the others mark the probe's point. */
const hoverPanel = ref<string>()
/**
 * The probe in the 3D view: the point of the surface under the pointer (or where the ray enters a
 * voxel store's grid), the panel it was picked in, the vessel it lies on.
 */
const probe3d = shallowRef<Probe3d>()
const hoverPoint = computed<Point | undefined>(() => {
  // the panel the pointer is in last told it: a 3D panel its pick, a 2D panel its point
  if (probe3d.value) return probe3d.value.um
  const uw = hover.value
  if (!uw) return undefined
  return plane.value ? onPlane(uw, plane.value) : uw
})
/** The pinned points, by number: only points of the result. */
const points = shallowRef<Pin[]>([])
/** Why a point was not pinned (off the mesh, the most pinned), until the points change. */
const pinNote = ref('')
/** The point whose marker, lines and entry are highlighted (hovered or focused). */
const highlight = ref<number>()

// the panels, one per selected variable: made when it is selected, freed when it is not
const panels = shallowRef<PanelModel[]>([])
/** The panels of a result on a mesh, and of a voxel store: the other is none. */
const meshPanels = computed(() => (meshShell ? (panels.value as Panel[]) : []))
const voxelPanels = computed(() => (voxelShell ? (panels.value as VoxelPanel[]) : []))

// the parts of the source's kind: the mesh renderers', or the voxel engine's
const meshShell = meshSource
  ? useMeshShell(meshSource, shared, {
      slide: () => props.slide,
      written,
      meta: () => meshMeta.value ?? meshSource.meta,
      scene: sceneOf,
      hoverPoint,
      points,
      scales: session.scales,
      fail: failFrame,
      loaded: () => {
        frameError.value = ''
      },
      panelKeys: () => panels.value.map((p) => p.key),
      opacity,
      any3d,
      is3d: is3dOf,
    })
  : undefined
/**
 * The pressure lines of a voxel store: about 12 round levels over its pressure's range
 * (pressure-levels.ts `niceLevels`), and their step; none without its pressure.
 */
const voxelPressure = (() => {
  const range = pressureShown ? voxelSource?.extent(`flow:${PRESSURE_IMAGE}`, 0) : undefined
  return range && range[1] > range[0] ? niceLevels(range[0], range[1], PRESSURE_LEVELS) : undefined
})()
/** The trees `vessels.shown` shows, a bit per tree of the store's. */
const shownMask = computed(() => treeMask(vessels.shown.value, vesselTrees))
/** The tags the panel of `key` outlines, a bit per tag of the store's. */
const tagMaskOf = (key: string) => {
  const shown = settings.tags.of(key)
  return voxelTagNames.reduce((mask, name, k) => (shown.includes(name) ? mask | (1 << k) : mask), 0)
}
/** What the panel of `key` draws of the perfusion: its pressure lines, arrows and flow lines. */
const plinesOf = (key: string) => pressureShown && settings.plines.of(key) === '1'
const arrowsOn = (key: string) => flowShown && settings.arrows.of(key) === '1'
const flinesOn = (key: string) => flowShown && settings.flines.of(key) === '1'
/** What the Lines bar draws over voxel panel `p` (voxel-shell.ts `VoxelLines`). */
function voxelLinesOf(p: PanelModel): VoxelLines {
  // none where the vectors chosen draw in its place or the velocity is zero everywhere
  const flowOn = !flowOffOf(p.key) && (flinesOn(p.key) || arrowsOn(p.key))
  const tags = tagMaskOf(p.key)
  // a panel whose vessels are off draws none; the others as tubes or lines
  const style = settings.vstyle.of(p.key)
  return {
    ...(edgesOf(p.key) ? { edges: true } : {}),
    ...(tags !== 0
      ? {
          tags: {
            shown: tags,
            colours: voxelTagColours,
            outside: voxelTagOutside,
            inside: voxelTagInside,
          },
        }
      : {}),
    ...(plinesOf(p.key) && voxelPressure ? { pressure: voxelPressure.levels } : {}),
    ...(flowOn
      ? { flow: { lines: flinesOn(p.key), arrows: arrowsOn(p.key), arrowOpacity: aop.value } }
      : {}),
    ...(vesselTrees.length > 0 && style !== 'off'
      ? {
          vessels: {
            style,
            colour: settings.vcolour.of(p.key),
            trees: shownMask.value,
            opacity: vessels.opacity.value,
          },
        }
      : {}),
  }
}
/** The atlas's budget of a voxel store, MiB, and what to say of a `budget` which is none. */
const budget = parseBudget(props.budget)
const vectorOptions = computed(() =>
  voxelSource ? vectorLayers(voxelSource.meta, written.value) : [],
)
/** The vectors the panel of `key` draws; none: its flow is the Lines bar's. */
const vectorOf = (key: string) =>
  vectorOptions.value.find((v) => v.key === settings.vectors.of(key))
/**
 * A voxel store whose velocity is zero in every voxel (an avascular box in a bath): its flow,
 * which would draw nothing, is off.
 */
const stillFlow =
  flowShown &&
  VELOCITY_IMAGES.every((name) => {
    const range = voxelSource?.extent(`flow:${name}`, 0)
    return range?.[0] === 0 && range[1] === 0
  })
/**
 * Why the panel of `key` draws no flow of a voxel store: the vectors it shows draw in its place,
 * or the store's velocity is zero everywhere; else undefined.
 */
function flowOffOf(key: string): string | undefined {
  if (!flowShown) return undefined
  const vectors = vectorOf(key)
  if (vectors) return `The vectors chosen (${vectors.label}) are drawn in its place`
  return stillFlow ? 'The fluid velocity is zero throughout the grid: no flow is drawn' : undefined
}
/** The vectors of each panel at the time shown: what it draws, and what it has to say. */
const vectorStates = computed(() =>
  panelKeys().map((key) => ({
    key,
    layer: vectorOf(key),
    ...vectorsAt(vectorOf(key), t.value, is3dOf(key)),
  })),
)
/**
 * The legends of the vectors drawn, one per layer among the panels (panels which show the same
 * layer in the same view share it), and what each has to say.
 */
const vectorLegends = computed(() => {
  const seen = new Map<string, { key: string; label: string; units: string } & VectorState>()
  for (const state of vectorStates.value) {
    const layer = state.layer
    if (!layer || seen.has(layer.key)) continue
    seen.set(layer.key, {
      key: layer.key,
      label: layer.label,
      units: layer.units,
      ...(state.flow ? { flow: state.flow } : {}),
      ...(state.note ? { note: state.note } : {}),
    })
  }
  return [...seen.values()]
})
const voxelShell = voxelSource
  ? useVoxelShell(voxelSource, shared, {
      budget: budget.value,
      flow: (p, time) => vectorsAt(vectorOf(p.key), time, is3dOf(p.key)).flow,
      panels: () => panels.value,
      iso: (p) => isoOf(p),
      lines: (p) => voxelLinesOf(p),
      scaleKnown: (p) => (p as VoxelPanel).scaleKnown,
      played: () => ({
        speed: speed.value,
        loop: loop.value,
        note: playback.note.value,
        steps: playback.steps(),
      }),
    })
  : undefined
const voxelContext = voxelSource &&
  voxelShell && {
    source: voxelSource,
    t,
    scales: session.scales,
    sample: (key: string) => voxelShell.sample(key),
    slice: sceneOf,
    ready: (p: PanelModel, time: number) => voxelShell.ready(p, time),
    probe: hoverPoint,
    pins: points,
    courseKeys: () => panels.value.filter((p) => !isSteadyKey(p.key)).map((p) => p.key),
    pictured: voxelShell.firstPicture,
    courseTicks: throttleGroup(COURSE_MS),
  }

/** What the points lie on: the mesh, or the grid of a voxel store. */
const ground = groundOf(source)
/** A point is the result's: of the mesh, or within the voxel grid's box. */
function onResult(um: readonly number[]): boolean {
  return pointOnSource(source, um, meshShell?.onMesh)
}
/**
 * The points of `text` (the URL's or the host's): those the session holds when it holds these,
 * with their numbers (another store, another run), else numbered anew in their order; those on
 * the mesh, at most MAX_PINS. What was dropped goes to `pinNote`.
 */
function pinsOf(text: string | undefined): Pin[] {
  const kept = session.pins
  if (kept && formatPins(kept) === (text ?? '')) {
    const mine = kept.filter((p) => p.um.length === dimension)
    const on = mine.filter((p) => onResult(p.um))
    const off = mine.length - on.length
    const notes = [
      otherDimension(
        kept.filter((p) => p.um.length !== dimension).map((p) => p.um),
        dimension,
      ),
    ]
    notes.push(offNote(off, ground))
    pinNote.value = notes.filter(Boolean).join(' ')
    return on
  }
  const { pins, note } = pinsFromUrl(text, dimension, onResult, ground)
  pinNote.value = note
  return pins
}
points.value = pinsOf(props.pins)
// the host's points: shown, not reported back (the host knows them)
watch(
  () => props.pins,
  (text) => {
    if ((text ?? '') !== formatPins(points.value)) points.value = pinsOf(text)
  },
)
watch(
  points,
  (next) => {
    session.pins = next
    if (highlight.value !== undefined && !next.some((p) => p.n === highlight.value)) {
      highlight.value = undefined
    }
  },
  { immediate: true },
)
// points the mesh does not have leave the address as they left the view
if (props.pins !== undefined && formatPins(points.value) !== props.pins) {
  emit('pins', formatPins(points.value))
}

/** The user's points: shown, and reported. */
function commit(next: Pin[]): void {
  say('')
  points.value = next
  emit('pins', formatPins(next))
}

/** `text` in the status of the points: said again when it is said again. */
function say(text: string): void {
  pinNote.value = ''
  if (text) {
    void nextTick(() => {
      pinNote.value = text
    })
  }
}

/**
 * A click on the mesh or the grid pins its point (on the slice's plane in 3D), unless it is off
 * them or the most are pinned.
 */
function pinAt(uw: [number, number]): void {
  const um: Point = plane.value ? onPlane(uw, plane.value) : uw
  if (!onResult(um)) {
    say(offNote(1, ground))
    return
  }
  const next = addPin(points.value, um)
  if (next) commit(next)
  else say(tooMany())
}

/**
 * A click in the 3D view pins the point of the surface under it (rounded as the URL holds it, on
 * the mesh or the grid; of a voxel store's volume with no surface there, where the ray enters the
 * grid), unless there is none or the most are pinned. In the iso mode a click on no surface asks
 * for one: it may well be over the mesh or the grid, between its surfaces.
 */
function pinAt3d(picked: Picked | undefined, key: string): void {
  const um = picked && pointOnMesh(picked.um, picked.ray, onResult, picked.reach)
  if (!um) {
    say(!picked && modeOf(key) === 'iso' ? NO_SURFACE : offNote(1, ground))
    return
  }
  const next = addPin(points.value, um)
  if (next) commit(next)
  else say(tooMany())
}

/** Removes point `n`; all of them without one. */
function unpin(n?: number): void {
  commit(n === undefined ? [] : removePin(points.value, n))
}

/** Whether the variable of `key` has a panel: a layer of the mesh, or an image of the store. */
function hasPanel(key: string): boolean {
  return layers.value.some((l) => l.key === key)
}
/** The panel of the variable of `key`, drawn by the source's kind. */
function makePanel(key: string): PanelModel | undefined {
  if (meshShell) return meshShell.makePanel(key)
  return voxelContext && hasPanel(key) ? createVoxelPanel(key, voxelContext) : undefined
}
watch(
  selected,
  (keys) => {
    const before = new Map(panels.value.map((p) => [p.key, p]))
    const next: PanelModel[] = []
    for (const key of keys) {
      const panel = before.get(key) ?? makePanel(key)
      if (!panel) continue
      next.push(panel)
      before.delete(key)
    }
    for (const gone of before.values()) gone.dispose()
    // the slide states of the panels which went go with them
    meshShell?.keepSlides(keys)
    panels.value = next
  },
  { immediate: true },
)

// the levels of the iso-surfaces, by panel (iso.ts; a panel not there has the default): from the
// URL in panel order, kept while the panel is in another mode, so that the iso mode opens again
// on the levels the user entered (a number or `off`) and on the default ones (`auto`) beside
// them; the default ones at 25, 50 and 75 % of the panel's colour range, following it
const isoSlots = shallowRef<Record<string, readonly IsoSlot[]>>({})
const slotsOf = (key: string): readonly IsoSlot[] => isoSlots.value[key] ?? DEFAULT_ISO
/** Panel `p`'s levels, the `auto` ones in its colour range now (none in a range of no width). */
const isoSlotsOf = (p: PanelModel): IsoSlot[] =>
  autoLevels(slotsOf(p.key), p.range, scaleOf(p.range, p.log) === 'log')
/** The levels drawn of panel `p`. */
function isoOf(p: PanelModel): number[] {
  return isoLevels(isoSlotsOf(p))
}
/** The levels as the URL holds them. */
const isoText = () => formatIso(panelKeys().map(slotsOf))
/** The levels as the address holds them: the host's, or the last reported. */
let isoReported = props.iso ?? ''
/** The levels of `text` (the URL's or the host's), said when they are not all levels. */
function isoFrom(text: string | undefined): void {
  const keys = panelKeys()
  const { value, note } = parseIso(text, keys.length)
  isoSlots.value = Object.fromEntries(keys.map((key, k) => [key, value[k] ?? DEFAULT_ISO]))
  if (box) noteOf('iso', note)
}
/** The levels `next`, reported when the address changes with them. */
function setIso(next: Record<string, readonly IsoSlot[]>): void {
  isoSlots.value = next
  const text = isoText()
  if (text === isoReported) return
  isoReported = text
  report('iso', text)
}
/** The user set level `k` of the panel of `key`. */
function editIso(key: string, k: number, slot: IsoSlot): void {
  const slots = [...slotsOf(key)]
  slots[k] = slot
  noteOf('iso', '')
  setIso({ ...isoSlots.value, [key]: slots })
}
isoFrom(props.iso)
// levels which are none, or of panels not there, leave the address as the view shows them
if (box && props.iso !== undefined && isoText() !== props.iso) {
  isoReported = isoText()
  report('iso', isoReported)
}
watch(
  () => props.iso,
  (text) => {
    if ((text ?? '') === isoText()) return
    isoReported = text ?? ''
    isoFrom(text)
  },
)
/**
 * The iso-surfaces each panel drew last: of the values (their key) and levels (`1,2,3`), their
 * triangles, and when none the span of the field they are of (the renderer's `fieldSpan`).
 */
const isoCounts = shallowRef<
  Record<
    string,
    | { values: string; levels: string; triangles: number; span: [number, number] | undefined }
    | undefined
  >
>({})
// another panel, or one gone: the levels of those there (a new variable's the default), in the
// address
watch(selected, () => {
  const keys = new Set(panelKeys())
  const kept = <T,>(record: Record<string, T>) =>
    Object.fromEntries(Object.entries(record).filter(([key]) => keys.has(key)))
  setIso(kept(isoSlots.value))
  isoCounts.value = kept(isoCounts.value)
})
/**
 * Why mesh panel `p` draws no iso-surface, when its levels draw none of the values it has at the
 * time shown: `No iso-surface of S at 16 min: its values lie between 0.200 mM and 0.400 mM.` (or
 * `are uniform there (0.500 mM)`; `averaged to the vertices` for cell values); else ''.
 */
function noIsoNote(p: Panel): string {
  const frame = p.frame
  const values = p.meshValues
  const levels = isoOf(p)
  const drawn = isoCounts.value[p.key]
  if (!is3dOf(p.key) || modeOf(p.key) !== 'iso' || !frame || !values) return ''
  if (levels.length === 0 || !drawn || drawn.triangles > 0 || drawn.values !== values.key) return ''
  const extent = drawn.span
  if (drawn.levels !== levels.join() || !extent) return ''
  const units = unitsOf(p.key)
  const digits = distinctDigits(extent)
  const [a, b] = extent.map((v) => formatQuantity(v, units, digits))
  const at = formatTime(source.times[frame.t] ?? 0, unit)
  const which = values.kind === 'nodal' ? 'its values' : 'its values averaged to the vertices'
  const where = uniformSpan(extent)
    ? `are uniform there (${formatQuantity(extent[0], units)})`
    : `lie between ${a ?? ''} and ${b ?? ''}`
  return `No iso-surface of ${labelOf(p.key)} at ${at}: ${which} ${where}.`
}
/**
 * Why mesh panel `p` has no default levels, when its colour range has no width: `S is uniform at
 * all times (0.500 mM): it has no default iso levels.` (`at the 2 times written so far` while a
 * store is written or a run computed, `at 0 s` for the range of the time shown, `The colour range
 * of S has no width` for one entered); else ''.
 */
function uniformNote(p: Panel): string {
  const [lo, hi] = p.range
  if (!is3dOf(p.key) || modeOf(p.key) !== 'iso' || !hasAuto(slotsOf(p.key))) return ''
  if (!p.frame || !uniformSpan([lo, hi])) return ''
  const name = labelOf(p.key)
  const value = formatQuantity(lo, unitsOf(p.key))
  if (p.rangeMode === 'fixed') {
    return `The colour range of ${name} has no width (${value}): it gives no default iso levels.`
  }
  if (p.rangeMode === 'time') {
    const at = formatTime(source.times[p.frame.t] ?? 0, unit)
    return (
      `${name} is uniform at ${at} (${value}): its default iso levels, of the colour range of ` +
      'this time, are drawn at the times where it varies.'
    )
  }
  if (complete.value) {
    return `${name} is uniform at all times (${value}): it has no default iso levels.`
  }
  const n = written.value
  const times = n === 1 ? 'the one time' : `the ${String(n)} times`
  const so = source.kind === 'live' ? 'computed so far' : 'written so far'
  return `${name} is uniform at ${times} ${so} (${value}): it has no default iso levels yet.`
}

/**
 * The span of the field of each panel's cloud in the volume mode (the renderer's `fieldSpan`, for
 * cell values of their average at the vertices), of the values (their key) it drew.
 */
const volumeSpans = shallowRef<
  Record<string, { values: string; extent: [number, number] | undefined } | undefined>
>({})
watch(selected, () => {
  const keys = new Set(panelKeys())
  volumeSpans.value = Object.fromEntries(
    Object.entries(volumeSpans.value).filter(([key]) => keys.has(key)),
  )
})
/**
 * Why mesh panel `p` draws no cloud in the volume mode, when the values it has at the time shown
 * lie at or below the low end of its colour range (where the cloud is clear): `No cloud of S at
 * 16 min: its values lie at or below 0.20 mM, the low end of the colour range.` (`averaged to the
 * vertices` for cell values); else ''.
 */
function noCloudNote(p: Panel): string {
  const frame = p.frame
  const values = p.meshValues
  if (!is3dOf(p.key) || modeOf(p.key) !== 'volume' || !frame || !values) return ''
  const span = volumeSpans.value[p.key]
  const extent = span?.values === values.key ? span.extent : undefined
  if (!extent) return ''
  const [lo, hi] = p.range
  // a range of no width puts its value in the middle (the cloud's shader)
  if (hi > lo ? extent[1] > lo : extent[1] >= lo) return ''
  const at = formatTime(source.times[frame.t] ?? 0, unit)
  const which = values.kind === 'nodal' ? 'its values' : 'its values averaged to the vertices'
  const below = hi > lo ? 'at or below' : 'below'
  return (
    `No cloud of ${labelOf(p.key)} at ${at}: ${which} lie ${below} ` +
    `${formatQuantity(lo, unitsOf(p.key))}, the low end of the colour range.`
  )
}

const optionOf = (key: string) => layers.value.find((l) => l.key === key)
const labelOf = (key: string) => {
  const option = optionOf(key)
  return option?.label ?? option?.id ?? ''
}
const unitsOf = (key: string) => optionOf(key)?.units ?? ''
/**
 * The description of a voxel store's image of `key` (`null`: a store written before the engine
 * described its images); none for a result on a mesh.
 */
const voxelImage = (key: string) => {
  if (!voxelSource) return undefined
  const meta = voxelSource.meta
  const name = voxelSource.imageOf(key)
  return [...meta.fields, ...meta.properties].find((i) => i.name === name)
}
const imageInfoOf = (key: string) => (voxelSource ? (voxelImage(key)?.info ?? null) : undefined)
/** The label over a panel of several: its variable and units (`S (mM)`). */
const panelLabel = (key: string) => {
  const units = unitsOf(key)
  return units ? `${labelOf(key)} (${displayUnits(units)})` : labelOf(key)
}

// the layout of the panels: by their number, and the width of their room
const stage = ref<HTMLDivElement>()
const stageWidth = ref(0)
let stageObserver: ResizeObserver | undefined
onMounted(() => {
  // before the first paint (a ResizeObserver reports before it): no jump of the layout
  stageObserver = new ResizeObserver(([entry]) => {
    if (entry) stageWidth.value = entry.contentRect.width
  })
  if (stage.value) stageObserver.observe(stage.value)
})
const grid = computed(() => panelGrid(panels.value.length, stageWidth.value))
/** The cells of the grid which no panel takes. */
const spare = computed(() => grid.value.cols * grid.value.rows - panels.value.length)

// the slide under the mesh: shown or not, its brightness, contrast and opacity
const slideOn = ref(true)
const brightness = ref(0)
const contrast = ref(1)
const slideOpacity = ref(1)
const slideDisplay = computed(() => ({
  brightness: brightness.value,
  contrast: contrast.value,
  opacity: slideOpacity.value,
}))

// playback: one output time after the other at the session's speed, each once every panel can
// show it; after the last, the first again while looping (shell-playback.ts). The voxel engine
// steps it before each of its frames, by its plan; a mesh's panels on the animation frames.
const playback = usePlayback({
  t,
  written,
  playing,
  loop,
  speed,
  ready: (next) => panels.value.every((p) => p.ready(next)),
  driver: voxelShell?.driver ?? meshPlayback(() => panels.value),
  frames: (fn) => voxelShell?.beforeFrame(fn) ?? animationFrames(fn),
  what: source.kind === 'live' ? 'run' : 'store',
})
// `autoplay`: playback started once, on the mounted panels, when there are two times to play (a
// reader who asks for reduced motion opens paused all the same)
if (props.autoplay === '1' && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
  onMounted(() => {
    const stop = watch(
      written,
      (count) => {
        if (count < 2) return
        playing.value = true
        queueMicrotask(() => {
          stop()
        })
      },
      { immediate: true },
    )
  })
}

/** A voxel store is written whole (its run's record ended), as of the last refresh. */
const voxelComplete = ref(voxelSource?.complete() ?? false)
/** The run ended: every output time is written, and no refresh finds more. */
const complete = computed(() => (meshMeta.value ? meshMeta.value.complete : voxelComplete.value))
// a store which is still written: refresh on request, and as its updates tell
const REFRESH_MS = 5000
let refreshing: Promise<void> | undefined
let alive = true
/** The panels have shown a picture: the first is drawn (set below, from the status). */
const pictured = ref(false)
const offChange = source.on('change', () => {
  const was = written.value
  if (meshSource) meshMeta.value = meshSource.meta
  if (voxelSource) voxelComplete.value = voxelSource.complete()
  written.value = source.written()
  // the time asked for once it is written; else, at the last written time, the view follows
  // the new ones, from the first picture on
  if (wanted !== undefined) reachTime()
  else if (!playing.value && was > 0 && t.value === was - 1 && written.value > was) {
    if (pictured.value) t.value = written.value - 1
    else behind = true
  }
})

/**
 * One refresh at a time: the button and the updates share it. One which succeeds clears
 * `refreshError`; one which fails rejects with what went wrong, which its caller shows.
 */
function refresh(): Promise<void> {
  refreshing ??= source
    .refresh()
    .then(() => {
      refreshError.value = ''
    })
    .finally(() => {
      refreshing = undefined
    })
  return refreshing
}

/** The button's refresh: an error shows in `refreshError`. */
function refreshClicked(): void {
  refresh().catch((e: unknown) => {
    refreshError.value = errorSentence(e)
  })
}

// the updates of a store which is still written: a server pushes them, any other host is polled
// (a run in the browser tells its own, which its source reads itself); the run ending short is
// told in the status
/** The fetch of the updates and of a store opened again (the updates add the token). */
const plainFetch: RequestFetch = (request) => fetch(request)
const runEnd = ref<'' | 'failed' | 'stopped'>('')
let updates: Updates | undefined
let offUpdates: (() => void) | undefined
if (!complete.value && source.kind !== 'live') {
  void updatesFor(source, plainFetch, {
    // an error shows once the updates know it is none of a store made again (which is opened anew)
    refresh,
    onError: (e) => {
      refreshError.value = errorSentence(e)
    },
    pollMs: REFRESH_MS,
    onReopen: (next) => {
      emit('reopen', next)
    },
  }).then(
    (made) => {
      if (!alive) {
        made.close()
        return
      }
      updates = made
      offUpdates = made.subscribe((u) => {
        if (u.state === 'failed' || u.state === 'stopped') runEnd.value = u.state
      })
    },
    (e: unknown) => {
      // a server which wants a token now (it was revoked): the refresh button shows why
      refreshError.value = errorSentence(e)
    },
  )
}

onBeforeUnmount(() => {
  alive = false
  offUpdates?.()
  updates?.close()
  stageObserver?.disconnect()
  for (const p of panels.value) p.dispose()
  offChange()
  offOrbit?.()
  reportCam.flush()
})

/** A failed load (not a cancelled one): shown over the canvas. */
function failFrame(e: unknown): void {
  if (isAbort(e)) return
  frameError.value = errorSentence(e)
}

function onHover(key: string, um: [number, number] | null): void {
  hover.value = um ?? undefined
  hoverPanel.value = um ? key : undefined
  // the pointer is over a 2D panel: a pick of a 3D panel is no longer the probe
  if (um) probe3d.value = undefined
}

/** The pointer is over a 3D panel: a point of a 2D panel is no longer the probe. */
function leaveFlat(): void {
  hover.value = undefined
  hoverPanel.value = undefined
}

/** The probe in the 3D view: the point of the surface under the pointer, on the mesh. */
function onHover3d(key: string, picked: Picked | null): void {
  const um = picked ? pointOnMesh(picked.um, picked.ray, onResult, picked.reach) : undefined
  if (picked) leaveFlat()
  probe3d.value = picked
    ? {
        um: (um as [number, number, number] | undefined) ?? picked.um,
        panel: key,
        vessel: picked.vessel,
      }
    : undefined
}

/**
 * The probe in the 3D view of a voxel store: the point picked under the pointer (VoxelView), of
 * the time shown only: a pick of another time is not shown (the panel picks again at the time
 * shown).
 */
function onVoxelPick(key: string, picked: VoxelPick | null, time: number): void {
  if (picked) leaveFlat()
  probe3d.value = voxelPickTold(probe3d.value, key, picked, time, t.value)
}
/**
 * The panel the probe was last read in, whether it is a 3D view, and its mode there. Before the
 * pointer has been in one, the panels answer for it: the readout is there for any 3D panel, and
 * names what it reads where every panel reads the same.
 */
const probePanel = computed(() => probe3d.value?.panel ?? hoverPanel.value)
const probeIs3d = computed(() => {
  const key = probePanel.value
  return key === undefined ? any3d.value : is3dOf(key)
})
/** The mode of the panel the probe is in, in its 3D view; none on a 2D slice. */
const probeMode = computed(() => {
  const key = probePanel.value
  if (key !== undefined) return is3dOf(key) ? modeOf(key) : undefined
  return all3d.value ? settings.mode.common() : undefined
})
// a new time: a voxel store's point on an iso-surface was picked on the time before's, and is not
// shown under the new one until picked again there; where a ray enters the grid and the tubes are
// the same at every time
if (voxelSource) {
  watch(t, () => {
    if (probe3d.value) probe3d.value = probeAtNewTime(probe3d.value)
  })
}

const status = computed<ViewerStatus>(() => {
  const list = panels.value
  const behind = written.value > 0 && list.some((p) => !p.current)
  return {
    drawn: list.every((p) => p.drawn) ? list.map((p) => p.drawn).join(' ') : '',
    drawnRange: list.every((p) => p.drawnRange) ? list.map((p) => p.drawnRange).join(' ') : '',
    drawnSlice: list.every((p) => p.drawnSlice) ? list.map((p) => p.drawnSlice).join(' ') : '',
    drawnScale: list.every((p) => p.drawnScale) ? list.map((p) => p.drawnScale).join(' ') : '',
    busy:
      (meshShell?.busyLoads.value ?? 0) > 0 ||
      meshPanels.value.some((p) => p.frameLoading) ||
      list.some((p) => p.scanning) ||
      behind ||
      (meshShell?.slideBusy.value ?? false),
    written: written.value,
  }
})
watch(
  status,
  (s) => {
    emit('status', s)
  },
  { immediate: true },
)

/** Reading the totals failed (TotalsPlot), until a read succeeds again. */
const totalsError = ref('')
/** Reading the run information failed (RunAbout), until a read succeeds again. */
const aboutError = ref('')

/**
 * Reads `read` now (or once `after` holds) and again whenever the times written grow or the run
 * ends (a run going on rewrites its totals and its record): each read aborts the one before it;
 * `set` takes what it read, `fail` what to tell of a failure (`''` once a read succeeds again).
 */
function follow<T>(
  read: ((signal: AbortSignal) => Promise<T>) | undefined,
  set: (value: T) => void,
  fail: (message: string) => void,
  what: string,
  after: () => boolean = () => true,
): void {
  if (!read) return
  let controller: AbortController | undefined
  watch(
    () => [written.value, complete.value, after()] as const,
    () => {
      if (!after()) return
      controller?.abort()
      const ours = new AbortController()
      controller = ours
      read(ours.signal).then(
        (value) => {
          if (ours.signal.aborted) return
          fail('')
          set(value)
        },
        (error: unknown) => {
          if (isAbort(error)) return
          const why = error instanceof Error ? error.message : String(error)
          fail(errorSentence(`${what} could not be read: ${why}`))
        },
      )
    },
    { immediate: true },
  )
  onBeforeUnmount(() => controller?.abort())
}

watch(
  () => status.value.drawn,
  (drawn) => {
    if (drawn) pictured.value = true
  },
  { immediate: true },
)
// the first picture drawn: a view which waited on it follows the newest output time
watch(pictured, (now) => {
  if (!now || !behind) return
  behind = false
  if (!playing.value && wanted === undefined) t.value = written.value - 1
})
/**
 * The totals of the run over their own times, as last read: of a store which has them. A voxel
 * store's are read once the first picture is drawn: some fifty of them, a request or two each,
 * which would hold up its bricks.
 */
const totals = shallowRef<Totals>()
follow(
  source.totals && (meshMeta.value?.totals ?? voxelSource !== undefined)
    ? source.totals.bind(source)
    : undefined,
  (next) => (totals.value = next),
  (text) => (totalsError.value = text),
  'the totals',
  () => !voxelSource || pictured.value,
)
/**
 * The totals the plot shows: a result on a mesh's over the output times written, never ahead of
 * the time bar (its totals of a time are written before the time is said written); a voxel
 * store's over their own times.
 */
const totalsOfTimes = computed(() =>
  meshSource && totals.value ? totalsUpTo(totals.value, written.value) : totals.value,
)
/** The totals plot: of a result on a mesh whose store has them, of a voxel store with any. */
const totalsShown = computed(() =>
  meshSource ? meshMeta.value?.totals === true : (totals.value?.series.length ?? 0) > 0,
)
/**
 * The record of the run, as last read: of a result on a mesh whose store has it, of a voxel
 * store.
 */
const record = shallowRef<RunRecord | null>(null)
follow(
  meshMeta.value?.run || voxelSource ? source.record.bind(source) : undefined,
  (next) => (record.value = next),
  (text) => (aboutError.value = text),
  'the run information',
)
/**
 * What went wrong, over the canvases: loading values, looking for new times, the slide, the
 * voxel engine (its bricks, its GPU), a voxel store's time courses.
 */
const stageErrors = computed(() => {
  const tileError = meshShell?.tileError.value
  return [
    ...new Set([
      frameError.value,
      refreshError.value,
      meshShell?.slideError.value ?? '',
      totalsError.value,
      aboutError.value,
      tileError ? errorSentence(tileError) : '',
      voxelShell?.trouble.value ?? '',
      ...panels.value.map((p) => {
        if (!p.courseError) return ''
        const what = `the time course of ${labelOf(p.key)}`
        return errorSentence(`${what} could not be read: ${p.courseError}`)
      }),
    ]),
  ].filter(Boolean)
})
/** The pressure lines of a mesh drawn in the 3D view: of the result's pressure, in some panel. */
const pressureLines3d = computed(() =>
  meshShell && panelKeys().some((key) => is3dOf(key) && plinesOf(key))
    ? meshShell.pressureLines
    : undefined,
)
/**
 * The legends of the perfusion drawn: one, or one per panel (named) where the panels' arrows
 * differ; the pressure lines' step in the first (the levels are the result's: the same in every
 * panel which draws them).
 */
const flowLegendsShown = computed(() => {
  if (voxelShell) {
    // a voxel store's pressure lines are drawn on a slice and on the cutaway's faces
    const onPlane = (key: string) => !is3dOf(key) || modeOf(key) === 'cutaway'
    const drawn = panelKeys().some((key) => plinesOf(key) && onPlane(key))
    return voxelFlowLegends(
      drawn ? voxelPressure?.step : undefined,
      // the vectors a panel shows have a legend of their own
      voxelPanels.value.map((p) => ({
        key: p.key,
        flow: vectorOf(p.key) ? undefined : voxelShell.flowOf(p),
      })),
      labelOf,
    )
  }
  if (!meshShell) return []
  const flat = panelKeys().some((key) => !is3dOf(key) && plinesOf(key))
    ? Object.values(meshShell.flowKeys.value).find((key) => key && key.levels.length > 0)?.step
    : undefined
  const step = pressureLines3d.value?.step ?? flat
  const lines = step !== undefined && Number.isFinite(step) ? step : undefined
  return flowLegends(
    lines,
    panels.value.map((p) => ({ key: p.key, arrows: meshShell.arrowsOf(p.key, arrowsOn(p.key)) })),
    labelOf,
  )
})
/**
 * What the view tells beside them: what of the URL it does not know, what the 3D view cannot
 * draw, the budget asked for where it is none, what the voxel engine says of its budget.
 */
const stageNotices = computed(() =>
  [
    ...Object.values(urlNotes.value),
    tagNameNote.value,
    noFlowNote.value,
    ...panelNotices.value,
    ...voxelNotices.value,
    voxelShell ? budget.note : '',
    voxelShell?.note.value ?? '',
  ].filter(Boolean),
)
/**
 * What a result whose tags the address cannot name says (panel-view.ts `tagInUrl`): they are
 * outlined as any other tag, and left out of `tags=`, which a link then does not carry.
 */
const tagNameNote = computed(() => {
  const odd = tagNames.filter((name) => !tagInUrl(name))
  if (odd.length === 0) return ''
  const many = odd.length > 1
  return (
    `The address cannot name the tag${many ? 's' : ''} ${odd.join(', ')} ` +
    `(a comma lists the tags of a panel, a semicolon the panels', ${NO_TAGS} is none of them): ` +
    `${many ? 'they are' : 'it is'} outlined as any other, and a link does not carry ` +
    `${many ? 'them' : 'it'}.`
  )
})
/**
 * What a voxel store without the velocity (a run before it was stored) says where the host asks
 * for its flow, and one without its pressure where it asks for the pressure lines: none drawn,
 * nor offered.
 */
const noFlowNote = computed(() => {
  if (!voxelSource) return ''
  /** Some panel is asked for it: one value for every panel, or one of the panels'. */
  const asked = (text: string | undefined) =>
    (text ?? '').split(';').some((part) => part.trim() === '1')
  return [
    !flowShown && (asked(props.arrows) || asked(props.flines))
      ? 'The store holds no velocity (a run before it was stored): no flow is drawn.'
      : '',
    !pressureShown && asked(props.plines)
      ? 'The store holds no pressure: no pressure lines are drawn.'
      : '',
  ]
    .filter(Boolean)
    .join(' ')
})
/**
 * What the voxel panels say of their pictures (held in part by the atlas at rest, a cut
 * iso-surface), each once, with the variables of the panels which say it when others do not.
 */
const voxelNotices = computed(() =>
  voxelShell
    ? groupNotices(
        voxelPanels.value.map((p) => ({
          label: labelOf(p.key),
          sentences: voxelShell.sentencesOf(p),
        })),
      )
    : [],
)
/**
 * What the panels of the 3D view tell: their renderers' sentences, each once, with the variables
 * of the panels which tell it when others do not; and why a panel draws no iso-surface or no
 * cloud.
 */
const panelNotices = computed(() => {
  const told = groupNotices(
    panels.value
      .filter((p) => is3dOf(p.key))
      .map((p) => ({ label: labelOf(p.key), sentences: notice3d.value[p.key] ?? [] })),
  )
  const none = meshPanels.value
    .flatMap((p) => [noIsoNote(p) || uniformNote(p), noCloudNote(p)])
    .filter(Boolean)
  return [...told, ...none]
})

const T = source.times.length
/** After the count of the times: of how many, written to a store or computed in the browser. */
const made = source.kind === 'live' ? 'computed' : 'written'
const progressText = computed(() =>
  runEnd.value
    ? ` of ${String(T)} ${T === 1 ? 'time' : 'times'} ${made}, the run ${runEnd.value === 'failed' ? 'failed' : 'was stopped'}`
    : complete.value
      ? written.value === 1
        ? ' time'
        : ' times'
      : ` of ${String(T)} ${T === 1 ? 'time' : 'times'} ${made}`,
)
/** The time of the frames shown (the first panel's: they show the same). */
const timeShown = computed(() =>
  formatTime(source.times[meshShell ? (meshPanels.value[0]?.frame?.t ?? 0) : t.value] ?? 0, unit),
)
/** The study by name; the scene, and the slide it lies on, beside it. */
const title = computed(() => (meshMeta.value ? fileTitle(meshMeta.value.study) : source.title))
/** The study's file, or the store's place: the title's hint. */
const titleHint = computed(() => meshMeta.value?.study ?? source.href)
const facts = computed(() => {
  const meta = meshMeta.value
  if (!meta) return []
  // the scene by name, unless it says nothing more (`scene.json`, or the study's name)
  const scene = fileTitle(meta.scene)
  const out =
    scene === 'scene' || scene === title.value
      ? []
      : [{ key: 'scene', value: scene, title: meta.scene }]
  const slide = meta.slide
  if (slide) out.push({ key: 'slide', value: slide.name, title: slide.name })
  const n = meta.refinements
  if (n > 0)
    out.push({ key: 'refined', value: `${String(n)}\u00d7`, title: `${String(n)} refinements` })
  return out
})

/** The slice in words: `the slice z = 300.0 µm`; empty in 2D. */
const sliceWords = computed(() =>
  plane.value
    ? `the slice ${AXIS_NAMES[plane.value.axis]} = ${formatPosition(plane.value.position)} µm`
    : '',
)

/** The 3D view in words: `in 3D, cut at z = 300.0 µm`. */
const view3dWords = computed(() =>
  plane.value && clip.value
    ? `in 3D, cut at ${AXIS_NAMES[plane.value.axis]} = ${formatPosition(plane.value.position)} µm`
    : 'in 3D',
)

/**
 * What the mode of a panel's 3D view draws of cell values averaged to the vertices; none: as they
 * are.
 */
function averagedFor(key: string): string | undefined {
  if (!is3dOf(key)) return undefined
  const mode = modeOf(key)
  return mode === 'iso' ? 'the iso-surfaces' : mode === 'volume' ? 'the volume' : undefined
}
/** What the 3D view draws of panel `p`'s values averaged to the vertices (a mesh's cell values). */
function averagedOf(p: PanelModel): string | undefined {
  if (!meshSource) return undefined
  return placementOf((p as Panel).layer, meshSource.properties) !== 'vertex'
    ? averagedFor(p.key)
    : undefined
}

/** The iso-surfaces of a panel in words, in the iso mode: `, iso-surfaces at 1, 2 and 3 mM`. */
function isoWords(p: PanelModel): string {
  if (modeOf(p.key) !== 'iso') return ''
  const levels = isoOf(p)
  const last = levels.at(-1)
  if (last === undefined) return ', no iso-surface'
  const digits = distinctDigits(levels)
  const shown = levels.map((v) => formatNumber(v, digits))
  const list =
    shown.length === 1
      ? (shown[0] ?? '')
      : `${shown.slice(0, -1).join(', ')} and ${shown.at(-1) ?? ''}`
  const units = displayUnits(unitsOf(p.key))
  const at = `${list}${units ? `\u00a0${units}` : ''}`
  return `, ${levels.length === 1 ? 'an iso-surface' : 'iso-surfaces'} at ${at}`
}

/** A panel's canvas in words: the variable, the time, the colormap and its range. */
function describe(p: PanelModel): string {
  const name = labelOf(p.key)
  const mesh = meshShell ? (p as Panel) : undefined
  /** The values of the time shown are there: a mesh panel's frame, a voxel store's written. */
  const shown = mesh ? mesh.frame !== undefined : written.value > 0
  const what = mesh ? 'mesh' : 'grid'
  const [lo, hi] = p.range
  const u = unitsOf(p.key)
  const categories = voxelImage(p.key)?.display?.categories
  if (categories)
    return `${readable(name)} at ${timeShown.value}, ${categories.map((c) => c.label).join(', ')}`
  const range = `${p.colormap} from ${formatQuantity(lo, u)} to ${formatQuantity(hi, u)}`
  if (is3dOf(p.key)) {
    if (!shown) return `The ${what} of ${title.value} ${view3dWords.value}`
    const none = mesh ? noIsoNote(mesh) || uniformNote(mesh) || noCloudNote(mesh) : ''
    const volume = modeOf(p.key) === 'volume' ? ', as a cloud' : ''
    const at = isSteadyKey(p.key) ? '' : ` at ${timeShown.value},`
    return (
      `${readable(name)} ${view3dWords.value}${isoWords(p)}${volume},${at} ${range}` +
      (none ? `. ${none}` : '')
    )
  }
  const where = plane.value ? sliceWords.value : `the ${what}`
  if (!shown) return `${plane.value ? 'The slice' : `The ${what}`} of ${title.value}`
  const at = isSteadyKey(p.key) ? '' : ` at ${timeShown.value}`
  return `${readable(name)} on ${where}${at}, ${range}`
}

/** The probe's rows: the pressure not among them, the probe's perfusion has it. */
const probeRows = computed<ProbeRow[]>(() =>
  panels.value
    .filter((p) => !(meshSource?.flow && p.key.startsWith('flow:')))
    .map((p) => ({
      key: p.key,
      label: labelOf(p.key),
      units: unitsOf(p.key),
      value: p.probeValue,
      category:
        p.probeValue === undefined
          ? undefined
          : voxelImage(p.key)?.display?.categories?.[p.probeValue]?.label,
      ...(p.probeLevel === undefined ? {} : { level: p.probeLevel }),
      ...(p.probeReading ? { reading: true } : {}),
    })),
)
/**
 * The perfusion for the probe, where the result has one: at the point under the pointer, else
 * at the pinned point highlighted.
 */
const flowProbe = computed(() => {
  const flow = meshSource?.flow
  if (!flow || !meshShell) return undefined
  const under = meshShell.hoverHit.value
  if (under) return { dimension, at: flowAt(flow, dimension, under), pin: undefined }
  const pin = points.value.find((p) => p.n === highlight.value)
  const hit = pin && meshShell.pinHits.value.find((h) => h.key === pinKey(pin))?.hit
  return {
    dimension,
    at: hit && flowAt(flow, dimension, hit),
    pin: pin?.n,
  }
})
/** The panels which have a time course: not those of a steady variable (the pressure). */
const coursePanels = computed(() => panels.value.filter((p) => !isSteadyKey(p.key)))
const courseSeries = computed<CourseSeries[]>(() =>
  coursePanels.value.map((p) => ({
    key: p.key,
    label: labelOf(p.key),
    units: unitsOf(p.key),
    lines: points.value.map((pin) => ({ n: pin.n, points: p.courses[pinKey(pin)] ?? [] })),
  })),
)
/** The loading of the time courses, while it goes on. */
const courseNote = computed(() => {
  if (coursePanels.value.length === 0) {
    return 'The variables shown are the same at every time: they have no time course.'
  }
  const progress = coursePanels.value.flatMap((p) => (p.courseProgress ? [p.courseProgress] : []))
  if (progress.length === 0) return ''
  // of the times written, those every lane holds: each line of each lane has its point there
  const of = Math.max(...progress.map(([, n]) => n))
  const lines = courseSeries.value.flatMap((s) => s.lines)
  const held = new Uint16Array(of)
  for (const line of lines) {
    for (const p of line.points) if (p.t < of) held[p.t] = (held[p.t] ?? 0) + 1
  }
  const done = held.filter((n) => n === lines.length).length
  return `Loading ${String(done)} of ${String(of)} times…`
})
/**
 * The time axis of the time courses: the written times' first and last, s. One array until they
 * change: a new one at each render (each value the probe reads) drew the plot anew.
 */
const courseSpan = computed<[number, number]>(() => [
  source.times[0] ?? 0,
  source.times[Math.max(written.value - 1, 0)] ?? 0,
])
/**
 * The level of a voxel store the time courses are read at; undefined for a mesh's, and where a
 * course stopped short (a read failed): its values are not all of that level's times.
 */
const courseLevel = computed(() =>
  coursePanels.value.some((p) => p.courseError)
    ? undefined
    : coursePanels.value.find((p) => p.courseLevel !== undefined)?.courseLevel,
)
/**
 * Why the panel of `key` draws no tag outlines (a voxel store's volume and iso views), else
 * undefined: its box off, saying it, and none of it in the legend.
 */
function tagsOffOf(key: string): string | undefined {
  return voxelSource && is3dOf(key) && modeOf(key) !== 'cutaway'
    ? "A voxel store outlines its tags on the 2D slice and the cutaway's faces"
    : undefined
}
/** The tags drawn in some panel, in the result's order, whatever order they were switched on in. */
const tagsShown = computed(() =>
  tagNames.filter((name) =>
    panelKeys().some((key) => !tagsOffOf(key) && settings.tags.of(key).includes(name)),
  ),
)
// the settings of a view (ViewSettings.vue): what this result offers, what the toolbar shows for
// every panel at once and a panel's popover for that panel, and what cannot apply
/** The tags of the controls: each with its name and the colour of its outline. */
const tagChoices = computed(() => tagNames.map((name) => ({ name, colour: swatch(name) })))
/** What the result offers; `views` where the panel chooses its own (a 3D result). */
const offerOf = (views: boolean): SettingsOffer => ({
  views,
  tags: tagChoices.value,
  pressure: pressureShown,
  flow: flowShown,
  // a mesh's perfusion draws its arrows and its pressure lines; a voxel store traces lines too
  flines: voxelSource !== undefined && flowShown,
  vesselStyles,
  vesselColours: voxelSource !== undefined,
  vectors: vectorOptions.value.map((v) => ({ key: v.key, label: v.label })),
})
const toolOffer = computed(() => offerOf(false))
const panelOffer = computed(() => offerOf(box !== undefined))
const onOff = (value: '0' | '1' | undefined) => (value === undefined ? undefined : value === '1')
/** What the panel of `key` shows of each setting. */
function valueOf(key: string): SettingsValue {
  const outlined = settings.tags.of(key)
  return {
    view: settings.view.of(key),
    mode: settings.mode.of(key),
    edges: edgesOf(key),
    tags: Object.fromEntries(tagNames.map((name) => [name, outlined.includes(name)])),
    plines: settings.plines.of(key) === '1',
    arrows: settings.arrows.of(key) === '1',
    flines: settings.flines.of(key) === '1',
    vectors: settings.vectors.of(key),
    vstyle: settings.vstyle.of(key),
    vcolour: settings.vcolour.of(key),
  }
}
/** Whether every panel outlines the tag of `name`; undefined where they differ. */
function commonTag(name: string): boolean | undefined {
  const keys = panelKeys()
  const first = keys[0]
  if (first === undefined) return tagsAtFirst.includes(name)
  const on = settings.tags.of(first).includes(name)
  return keys.every((key) => settings.tags.of(key).includes(name) === on) ? on : undefined
}
/** What every panel shows of each setting, undefined where they differ: the toolbar's controls. */
const commonValue = computed<SettingsValue>(() => ({
  view: settings.view.common(),
  mode: settings.mode.common(),
  edges: onOff(settings.edges.common()),
  tags: Object.fromEntries(tagNames.map((name) => [name, commonTag(name)])),
  plines: onOff(settings.plines.common()),
  arrows: onOff(settings.arrows.common()),
  flines: onOff(settings.flines.common()),
  vectors: settings.vectors.common(),
  vstyle: settings.vstyle.common(),
  vcolour: settings.vcolour.common(),
}))
/** Why a setting cannot apply to the panel of `key`. */
function offOf(key: string): SettingsOff {
  const is3d = is3dOf(key)
  const voxel3d = voxelSource !== undefined && is3d
  return {
    // the voxels' edges and the pressure's lines are drawn on the plane of the slice and on the
    // cut faces alike (voxel-shell.ts `linesOf`)
    ...(voxel3d && modeOf(key) !== 'cutaway'
      ? {
          edges: "A voxel store draws its edges on the 2D slice and the cutaway's faces",
          plines: "A voxel store draws its pressure lines on the 2D slice and the cutaway's faces",
        }
      : {}),
    ...(tagsOffOf(key) ? { tags: tagsOffOf(key) } : {}),
    ...(voxel3d ? { arrows: 'A voxel store draws its arrows on the 2D slice' } : {}),
    ...(flowOffOf(key) ? { flow: flowOffOf(key) } : {}),
    ...(!is3d && vesselStyles.length > 0
      ? { vessels: 'The vessel trees are drawn in the 3D view' }
      : {}),
    ...(!is3d ? { mode: 'The panel shows the 2D slice: the mode is of the 3D view' } : {}),
  }
}
/** Why a setting cannot apply to any panel: the same reason of each, else it still applies. */
const commonOff = computed<SettingsOff>(() => {
  const reasons = panelKeys().map(offOf)
  const all = (pick: (o: SettingsOff) => string | undefined) => {
    const first = reasons[0] && pick(reasons[0])
    return first && reasons.every((o) => pick(o) === first) ? first : undefined
  }
  return {
    edges: all((o) => o.edges),
    tags: all((o) => o.tags),
    plines: all((o) => o.plines),
    arrows: all((o) => o.arrows),
    flow: all((o) => o.flow),
    vessels: all((o) => o.vessels),
  }
})
/** The user switched the tag of `name` in the panel of `key`, or in every panel. */
function setTag(name: string, on: boolean, key?: string): void {
  // in the result's order, whatever order the user switched them on in: as the URL reads them
  const next = (shown: readonly string[]) =>
    on ? tagNames.filter((n) => n === name || shown.includes(n)) : shown.filter((n) => n !== name)
  if (key === undefined) settings.tags.update(next)
  else settings.tags.set(key, next(settings.tags.of(key)))
}
/**
 * Every panel takes the settings of the panel of `key`: through the choices of the controls of
 * every panel, so that the mode opens its iso levels and the edges stay for the store which
 * opens next, as the toolbar's own controls do.
 */
function applyToAll(key: string): void {
  viewChanged()
  settings.view.setAll(settings.view.of(key))
  chooseMode(settings.mode.of(key))
  chooseEdges(edgesOf(key))
  settings.tags.setAll(settings.tags.of(key))
  settings.plines.setAll(settings.plines.of(key))
  settings.arrows.setAll(settings.arrows.of(key))
  settings.flines.setAll(settings.flines.of(key))
  settings.vectors.setAll(settings.vectors.of(key))
  settings.vstyle.setAll(settings.vstyle.of(key))
  settings.vcolour.setAll(settings.vcolour.of(key))
}
/**
 * The tag legend: the tags outlined (a mesh's, a voxel store's where a panel draws them); of a
 * voxel store whose 3D panels outline none (it has no tags, they are off, or its volume and iso
 * views draw none), the vessel trees shown, its filters there, where the vessels drawn take their
 * trees' colours.
 */
const tagLegend = computed(() => {
  const outlined = tagsShown.value
  if (!voxelSource || !any3d.value || outlined.length > 0) {
    return {
      label: 'Outlines',
      entries: outlined.map((name) => ({ name, label: readable(name), colour: swatch(name) })),
    }
  }
  // the trees' colours where the vessels drawn take them (by tree, or a piece without a lumen
  // value), not where they are coloured by their lumen nor where none are drawn
  const shown = vessels.shown.value
  const drawn = vessels.opacity.value > 0 && voxelShell?.treeColoured.value === true
  return {
    label: 'Vessel trees',
    entries: drawn ? treeChoices.filter((tree) => shown.includes(tree.name)) : [],
  }
})
</script>

<template>
  <div class="shell">
    <header class="head">
      <div class="title">
        <h1 :title="titleHint">{{ title }}</h1>
        <span v-for="fact in facts" :key="fact.key" class="fact" :title="fact.title">
          <span class="fact-key">{{ fact.key }}</span> {{ fact.value }}
        </span>
      </div>
      <div class="state">
        <!-- the count keeps the width of the largest, so that the text does not move -->
        <span class="status"
          ><span class="count" :style="{ width: `${String(T).length}ch` }">{{ written }}</span
          >{{ progressText }}</span
        >
        <button
          v-if="!complete && !runEnd && source.kind !== 'live'"
          type="button"
          class="button small"
          aria-label="Refresh"
          title="Look for new output times"
          @click="refreshClicked"
        >
          Refresh
        </button>
      </div>
    </header>
    <ToolBar
      v-model:selected="selected"
      v-model:opacity="opacity"
      v-model:slide-on="slideOn"
      v-model:brightness="brightness"
      v-model:contrast="contrast"
      v-model:slide-opacity="slideOpacity"
      v-model:aop="aop"
      v-model:trees-shown="vessels.shown.value"
      v-model:vessel-opacity="vessels.opacity.value"
      v-model:whole-trees="vessels.whole.value"
      class="tools"
      :layers="layers"
      :offer="toolOffer"
      :value="commonValue"
      :off="commonOff"
      :slide-name="meshShell?.slideName.value"
      :slide-note="meshShell?.slideNote.value"
      :flow="flowShown"
      :trees="any3d ? treeChoices : []"
      :voxel="voxelSource !== undefined"
      :arrows-off="commonOff.arrows"
      :flow-off="commonOff.flow"
      @fit="fitView"
      @edges="(on) => chooseEdges(on)"
      @tag="(name, on) => setTag(name, on)"
      @plines="(on) => settings.plines.setAll(on ? '1' : '0')"
      @arrows="(on) => settings.arrows.setAll(on ? '1' : '0')"
      @flines="(on) => settings.flines.setAll(on ? '1' : '0')"
      @vectors="(key) => settings.vectors.setAll(key)"
      @vstyle="(style) => settings.vstyle.setAll(style)"
      @vcolour="(colour) => settings.vcolour.setAll(colour)"
    />
    <div
      ref="stage"
      class="stage"
      :style="{ '--cols': String(grid.cols), '--rows': String(grid.rows) }"
      :class="{ several: panels.length > 1 }"
    >
      <div ref="viewPanels" class="view-panels">
        <template v-if="meshShell">
          <div
            v-for="p in meshPanels"
            :key="p.key"
            class="view-panel"
            :data-layer="p.key"
            :data-drawn="p.drawn"
          >
            <MeshView3d
              v-if="is3dOf(p.key) && plane && orbit"
              :mesh="meshShell.mesh"
              :values="p.meshValues"
              :colormap="p.colormap"
              :range="p.range"
              :log="p.log"
              :opacity="opacity"
              :edges="edgesOf(p.key)"
              :tags="settings.tags.of(p.key)"
              :pins="points"
              :highlight="highlight"
              :cursor="probe3d?.panel === p.key ? undefined : probe3d?.um"
              :orbit="orbit"
              :description="describe(p)"
              :slice="plane"
              :clip="clip"
              :side="side"
              :mode="modeOf(p.key)"
              :iso="isoOf(p)"
              :flow="meshShell.flow3d"
              :pressure-lines="plinesOf(p.key)"
              :arrows="arrowsOn(p.key)"
              :arrow-opacity="aop"
              :vessels="meshSource?.vessels"
              :trees="treesOf(p.key)"
              :vessel-opacity="vessels.opacity.value"
              :whole-trees="vessels.whole.value"
              @arrows="
                (s) =>
                  (meshShell!.arrowsShown.value = { ...meshShell!.arrowsShown.value, [p.key]: s })
              "
              @hover="(picked) => onHover3d(p.key, picked)"
              @pin="(picked) => pinAt3d(picked, p.key)"
              @unpin="unpin"
              @highlight="(n) => (highlight = n)"
              @drawn="p.onDrawn"
              @notice="(sentences) => (notice3d = { ...notice3d, [p.key]: sentences })"
              @iso-drawn="
                (values, levels, triangles, span) =>
                  (isoCounts = told(isoCounts, p.key, { values, levels, triangles, span }))
              "
              @cloud-drawn="
                (values, extent) => (volumeSpans = told(volumeSpans, p.key, { values, extent }))
              "
              @error="(message) => emit('error', message)"
            />
            <MeshView
              v-else
              :mesh="meshShell.mesh"
              :values="p.meshValues"
              :colormap="p.colormap"
              :range="p.range"
              :log="p.log"
              :opacity="opacity"
              :edges="edgesOf(p.key)"
              :tags="settings.tags.of(p.key)"
              :pins="points"
              :highlight="highlight"
              :cursor="hoverPanel === p.key ? undefined : hover"
              :camera="camera"
              :description="describe(p)"
              :slide="slideOn ? meshShell.slideSource.value : undefined"
              :slide-display="slideDisplay"
              :slide-cache="meshShell.slideCache.value"
              :slice="plane"
              :flow="meshSource?.flow"
              :pressure-lines="plinesOf(p.key)"
              :flow-arrows="arrowsOn(p.key)"
              :arrow-opacity="aop"
              @flow-key="
                (key) =>
                  (meshShell!.flowKeys.value = { ...meshShell!.flowKeys.value, [p.key]: key })
              "
              @sliced="(slots) => (meshShell!.sliceSlots.value = slots)"
              @slide="(state) => meshShell!.onSlide(p.key, state)"
              @hover="(um) => onHover(p.key, um)"
              @pin="pinAt"
              @unpin="unpin"
              @highlight="(n) => (highlight = n)"
              @drawn="p.onDrawn"
              @error="(message) => emit('error', message)"
            />
            <span v-if="panels.length > 1" class="view-panel-label" aria-hidden="true">{{
              panelLabel(p.key)
            }}</span>
            <PanelSettings
              v-if="panels.length > 1"
              :label="panelLabel(p.key)"
              :offer="panelOffer"
              :value="valueOf(p.key)"
              :off="offOf(p.key)"
              @view="(v) => chooseView(v, p.key)"
              @mode="(v) => chooseMode(v, p.key)"
              @edges="(on) => chooseEdges(on, p.key)"
              @tag="(name, on) => setTag(name, on, p.key)"
              @plines="(on) => settings.plines.set(p.key, on ? '1' : '0')"
              @arrows="(on) => settings.arrows.set(p.key, on ? '1' : '0')"
              @flines="(on) => settings.flines.set(p.key, on ? '1' : '0')"
              @vectors="(key) => settings.vectors.set(p.key, key)"
              @vstyle="(style) => settings.vstyle.set(p.key, style)"
              @vcolour="(colour) => settings.vcolour.set(p.key, colour)"
              @all="applyToAll(p.key)"
            />
          </div>
        </template>
        <template v-else-if="voxelShell">
          <div
            v-for="p in voxelPanels"
            :key="p.key"
            class="view-panel"
            :data-layer="p.key"
            :data-drawn="p.drawn"
          >
            <VoxelView
              v-if="voxelShell.engine.value"
              :id="voxelShell.idOf(p)"
              :voxel="voxelShell"
              :panel="p"
              :drawn-key="voxelDrawnKey(p.key, t)"
              :range="p.range"
              :slice="sceneOf(p.key)"
              :camera="camera"
              :orbit="orbit"
              :box="source.box"
              :description="describe(p)"
              :pins="points"
              :highlight="highlight"
              :cursor="
                (is3dOf(p.key) ? probe3d?.panel : hoverPanel) === p.key ? undefined : hoverPoint
              "
              @drawn="p.onDrawn"
              @hover="(um) => onHover(p.key, um)"
              @pick="(picked, time) => onVoxelPick(p.key, picked, time)"
              @pin="pinAt"
              @pin3d="(picked) => pinAt3d(picked, p.key)"
              @unpin="unpin"
              @highlight="(n) => (highlight = n)"
            />
            <span v-if="panels.length > 1" class="view-panel-label" aria-hidden="true">{{
              panelLabel(p.key)
            }}</span>
            <PanelSettings
              v-if="panels.length > 1"
              :label="panelLabel(p.key)"
              :offer="panelOffer"
              :value="valueOf(p.key)"
              :off="offOf(p.key)"
              @view="(v) => chooseView(v, p.key)"
              @mode="(v) => chooseMode(v, p.key)"
              @edges="(on) => chooseEdges(on, p.key)"
              @tag="(name, on) => setTag(name, on, p.key)"
              @plines="(on) => settings.plines.set(p.key, on ? '1' : '0')"
              @arrows="(on) => settings.arrows.set(p.key, on ? '1' : '0')"
              @flines="(on) => settings.flines.set(p.key, on ? '1' : '0')"
              @vectors="(key) => settings.vectors.set(p.key, key)"
              @vstyle="(style) => settings.vstyle.set(p.key, style)"
              @vcolour="(colour) => settings.vcolour.set(p.key, colour)"
              @all="applyToAll(p.key)"
            />
          </div>
        </template>
        <div v-for="k in spare" :key="`spare${String(k)}`" class="view-panel-spare"></div>
      </div>
      <p v-if="written === 0" class="stage-note">
        No output time is {{ source.kind === 'live' ? 'computed' : 'written' }} yet.
      </p>
      <p
        v-else-if="plane && !all3d && meshShell?.sliceSlots.value === 0"
        class="stage-note"
        role="status"
      >
        The plane {{ AXIS_NAMES[plane.axis] }} = {{ formatPosition(plane.position) }} µm cuts
        nothing of the mesh.
      </p>
      <!-- what went wrong interrupts a screen reader; what the view tells waits its turn: a
           region of its own, there while empty, so that what comes into it is announced -->
      <div class="stage-messages" :class="{ labelled: panels.length > 1 }">
        <div v-if="stageErrors.length" class="stage-errors" role="alert">
          <p v-for="text in stageErrors" :key="text">{{ text }}</p>
        </div>
        <div class="stage-notices" :class="{ shown: stageNotices.length > 0 }" role="status">
          <p v-for="text in stageNotices" :key="text" class="stage-notice">{{ text }}</p>
        </div>
      </div>
      <!-- what playback has to say, over the panels' bottom right corner: of no room of its own -->
      <p class="play-note" role="status">{{ playback.note.value }}</p>
    </div>
    <SliceBar
      v-if="plane && box"
      class="slices"
      :plane="plane"
      :box="box"
      :view="settings.view.common()"
      :mode="settings.mode.common()"
      :any3d="any3d"
      :clip="clip"
      :side="side"
      @update:plane="moveSlice"
      @update:view="(v) => v && chooseView(v)"
      @update:mode="(v) => v && chooseMode(v)"
      @update:clip="chooseClip"
      @update:side="chooseSide"
    />
    <TimeBar
      v-model:playing="playing"
      v-model:loop="loop"
      v-model:speed="speed"
      :t="t"
      class="times"
      :times="source.times"
      :written="written"
      :unit="unit"
      @update:t="moveTime"
      @hold="playback.hold"
    />
    <aside class="side">
      <div class="legends">
        <template v-for="p in panels" :key="p.key">
          <section v-if="voxelImage(p.key)?.display?.categories" class="categories">
            <strong>{{ labelOf(p.key) }}</strong>
            <span v-for="(category, i) in voxelImage(p.key)?.display?.categories" :key="i">
              <i :style="{ backgroundColor: category.color }"></i>
              {{ i }} · {{ category.label
              }}{{ is3dOf(p.key) && category.hidden ? ' (hidden)' : '' }}
            </span>
          </section>
          <ColorLegend
            v-else
            v-model:colormap="p.colormap"
            v-model:range-mode="p.rangeMode"
            v-model:fixed="p.fixed"
            v-model:log="p.log"
            :range="p.range"
            :label="labelOf(p.key)"
            :units="unitsOf(p.key)"
            :note="p.rangeNote"
            :iso="
              is3dOf(p.key) && modeOf(p.key) === 'iso' && !voxelImage(p.key)?.display?.nearest
                ? isoSlotsOf(p)
                : undefined
            "
            :iso-auto="slotsOf(p.key).map((slot) => slot === 'auto')"
            :averaged="averagedOf(p)"
            :steady="isSteadyKey(p.key)"
            :hint="optionOf(p.key)?.hint"
            :info="imageInfoOf(p.key)"
            @iso="(k, slot) => editIso(p.key, k, slot)"
          />
        </template>
        <template v-for="v in vectorLegends" :key="`vectors-${v.key}`">
          <p v-if="v.note" role="status" class="vector-note">{{ v.note }}</p>
          <FlowLegend v-if="v.flow" :voxel="{ ...v.flow, label: v.label, units: v.units }" />
        </template>
        <FlowLegend
          v-for="legend in flowLegendsShown"
          :key="legend.key"
          :lines="legend.lines"
          :arrows="legend.arrows"
          :panel="legend.panel"
          :voxel="legend.voxel"
        />
        <ul v-if="tagLegend.entries.length" class="tags" :aria-label="tagLegend.label">
          <li v-for="entry in tagLegend.entries" :key="entry.name">
            <span class="swatch" :style="{ background: entry.colour }"></span>{{ entry.label }}
          </li>
        </ul>
      </div>
      <!-- the probe reads the result under the pointer, the time course the points pinned on
           it -->
      <ProbeReadout
        :rows="probeRows"
        :um="hoverPoint"
        :time="timeShown"
        :grid="
          voxelSource
            ? {
                inside: !!hoverPoint && onResult(hoverPoint),
                ...(probeMode === 'volume' ? { entry: probe3d?.surface === 'entry' } : {}),
              }
            : undefined
        "
        :iso="probeMode === 'iso'"
        :flow="flowProbe"
        :vessel="
          probeIs3d && (meshSource?.vessels || voxelSource?.caps.vessels)
            ? { at: probe3d?.vessel, label: treeLabel }
            : undefined
        "
      />
      <TimeCourse
        :series="courseSeries"
        :unit="unit"
        :pins="points"
        :highlight="highlight"
        :t="t"
        :time="source.times[t] ?? 0"
        :span="courseSpan"
        :note="courseNote"
        :level="courseLevel"
        :status="pinNote"
        :ground="ground"
        @unpin="unpin"
        @clear="unpin()"
        @highlight="(n) => (highlight = n)"
      />
      <!-- the totals and the run information, where the result has them -->
      <TotalsPlot
        v-if="totalsShown"
        :totals="totalsOfTimes"
        :unit="unit"
        :time="source.times[t] ?? 0"
      />
      <RunAbout
        v-if="meshMeta?.run || voxelSource"
        :record="record"
        :error="aboutError"
        :kind="voxelSource ? 'voxel' : 'fem'"
        :title="title"
        :href="source.href"
        :slide="meshShell?.aboutSlide.value"
      />
    </aside>
  </div>
</template>

<style scoped>
.categories {
  display: grid;
  gap: 5px;
}
.categories i {
  display: inline-block;
  width: 0.9em;
  height: 0.9em;
  border-radius: 2px;
  margin-right: 4px;
  vertical-align: middle;
}
.shell {
  display: grid;
  grid-template-areas:
    'head head'
    'tools tools'
    'stage side'
    'slices side'
    'times side';
  grid-template-rows: auto auto minmax(0, 1fr) auto auto;
  grid-template-columns: minmax(0, 1fr) 300px;
  box-sizing: border-box;
  height: 100%;
  min-height: 0;
}

.head {
  display: flex;
  grid-area: head;
  gap: 12px;
  align-items: baseline;
  justify-content: space-between;
  padding: 12px 16px 0;
}

.title {
  display: flex;
  gap: 14px;
  align-items: baseline;
  min-width: 0;
}

h1 {
  overflow: hidden;
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.fact {
  white-space: nowrap;
}

.fact-key {
  color: var(--_fg-soft);
  font-size: var(--_font-size-small);
}

.status {
  overflow: hidden;
  color: var(--_fg-soft);
  font-variant-numeric: tabular-nums;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.count {
  display: inline-block;
  text-align: right;
}

.state {
  display: flex;
  flex: none;
  gap: 8px;
  align-items: center;
}

.tools {
  grid-area: tools;
  padding: 10px 16px 12px;
  border-bottom: 1px solid var(--_line);
}

/* the errors over the notices, atop the panels; the canvas takes the pointer around them */
.stage-messages {
  position: absolute;
  top: 10px;
  right: 10px;
  left: 10px;
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-width: 560px;
  margin: 0 auto;
  pointer-events: none;
}

/* below the variables' labels over the panels, which they would hide */
.stage-messages.labelled {
  top: 34px;
}

.stage-errors,
.stage-notices.shown {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 8px 12px;
  border: 1px solid var(--_line);
  border-radius: 6px;
  background: var(--_bg-card);
  box-shadow: var(--_shadow);
  pointer-events: auto;
  /* over the top of the canvas only: its text (a URL, a CORS message) is there to be copied */
  user-select: text;
}

.stage-errors {
  color: var(--_error);
}

/* playback's note: over the panels' bottom right corner, of no room of its own */
.play-note {
  position: absolute;
  right: 12px;
  bottom: 12px;
  max-width: calc(100% - 24px);
  margin: 0;
  padding: 3px 8px;
  border: 1px solid var(--_line);
  border-radius: 6px;
  background: var(--_bg-card);
  color: var(--_fg-soft);
  font-size: 12px;
  pointer-events: none;
}

/* empty, unseen but still a live region: what comes into it is announced */
.play-note:empty {
  opacity: 0;
}

.stage-messages p {
  margin: 0;
  overflow-wrap: anywhere;
}

.stage {
  position: relative;
  grid-area: stage;
  min-height: 0;
  background: var(--_bg-soft);
}

/* the panels in their grid, a line between them */
.view-panels {
  display: grid;
  grid-template-rows: repeat(var(--rows), minmax(0, 1fr));
  grid-template-columns: repeat(var(--cols), minmax(0, 1fr));
  gap: 1px;
  height: 100%;
}

.several .view-panels {
  background: var(--_line);
}

.view-panel {
  position: relative;
  min-width: 0;
  min-height: 0;
  background: var(--_bg-soft);
}

.view-panel-spare {
  background: var(--_bg-soft);
}

/* the variable of a panel, over its top left corner */
.view-panel-label {
  position: absolute;
  top: 8px;
  left: 8px;
  max-width: calc(100% - 32px);
  overflow: hidden;
  padding: 1px 7px;
  border: 1px solid var(--_line);
  border-radius: 5px;
  background: color-mix(in srgb, var(--_bg-card) 88%, transparent);
  color: var(--_fg);
  font-size: var(--_font-size-small);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
  pointer-events: none;
}

.stage-note {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  margin: 0;
  color: var(--_fg-soft);
  pointer-events: none;
}

.times {
  grid-area: times;
  padding: 10px 16px;
  border-top: 1px solid var(--_line);
}

.slices {
  grid-area: slices;
  padding: 10px 16px;
  border-top: 1px solid var(--_line);
}

.legends {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.tags {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 12px;
  margin: -6px 0 0;
  padding: 0;
  list-style: none;
}

.tags li {
  display: inline-flex;
  gap: 6px;
  align-items: center;
}

.side {
  display: flex;
  grid-area: side;
  flex-direction: column;
  gap: 18px;
  min-width: 0;
  padding: 14px 16px;
  overflow-y: auto;
  border-left: 1px solid var(--_line);
}

@container (max-width: 719px) {
  .shell {
    grid-template-areas:
      'head'
      'tools'
      'stage'
      'slices'
      'times'
      'side';
    grid-template-rows: auto;
    grid-template-columns: minmax(0, 1fr);
    height: auto;
  }

  .head {
    flex-wrap: wrap;
    gap: 2px 12px;
  }

  /*
   * proportional to the element's width (its container's), also embedded narrow in a wide page:
   * a row of panels as tall as a panel of its width wants, each at least 240 px alone and 160 px
   * among others
   */
  .stage {
    --row-min: 240px;

    height: calc(var(--rows) * max(var(--row-min), min(72cqw / var(--cols), 60vh)));
  }

  .stage.several {
    --row-min: 160px;
  }

  .side {
    overflow: visible;
    border-top: 1px solid var(--_line);
    border-left: 0;
  }
}
</style>
