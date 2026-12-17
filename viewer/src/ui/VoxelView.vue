<!--
  The canvas of a voxel panel: the voxel engine of the page draws into it (voxel-shell.ts) the
  view of `panel` (its own, not the shell's: a turn of the camera changes it, the shell is not
  drawn again), and it tells when that view is on the screen whole (`drawn`, as MeshView
  tells its frames), what its variable at its time (`drawnKey`) in `range` on `slice`, in its
  colour scale. The pointer
  moves the view the panels share: in the 2D slice it pans (drag) and zooms (wheel) the camera
  `camera`, as the FEM viewer's slices (the picture's axes of slice/plane.ts, y downwards across
  z); in the 3D view it turns (drag), pans (Shift or the right button) and zooms (wheel) the orbit
  `orbit`. A double click fits the view. The keys of the focused canvas do the same (view-keys.ts):
  the arrows pan the slice, or turn the 3D view (pan it with Shift), + and - zoom, Home and 0 fit. In the 2D slice the probe is where the mouse is (`hover`:
  the picture's point, um, as MeshView tells it, through the camera), and where a touch taps. In
  the 3D view it is what the engine picks there (`pick`: the surface under the pointer, or where
  the ray enters the grid, and the time of the view it was picked in): picked on pointer moves,
  never per frame, one pick at a time, the latest position winning (pick-pass.ts `PickQueue`), and
  again where the view changes under a resting mouse or the panels' last tap (the shell's `tap`,
  one for all panels): it turned, a new time, drawn whole, or what a pick sees was drawn (the
  tubes, the iso-surfaces); not while a drag turns it (the shell's `turning`), and once at its end.
  A click without moving pins the point under it (`pin`: the slice's picture point; `pin3d`: what
  the engine picks there, once no second click follows), a click on a point's marker removes it
  (`unpin`), a tap on a marker highlights it first. The markers of the pinned points sit where the
  engine projects them (`screenOf`): on the slice, `off` (hollow) those off its plane; in the 3D
  view, `off` those in the part the clip removes, and `behind` (hidden) those behind what the view
  shows there, by a pick at each marker a few times a second while the view changes, one at a
  time among the engine's picks and after the probe's (`later`). The probe's point of another
  panel (`cursor`) is marked too.
-->
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from 'vue'
import { orbitBy, panBy, zoomBy } from '../gpu3d/orbit'
import { View } from '../gpu/view'
import { planeBounds, type Box3 } from '../slice/plane'
import { PickQueue, type VoxelPick } from '../../voxel/gpu/pick-pass'
import type { PanelView } from '../../voxel/render/engine'
import type { CameraLink } from './camera'
import type { OrbitLink } from './orbit-link'
import { lookBehind } from './marker-looks'
import { pinKey, type Pin } from './pins'
import { throttle } from './throttle'
import { DOUBLE_MS, DOUBLE_SLOP } from './view3d'
import { KEY_PX, KEYS_2D, KEYS_3D, panStep, viewKey } from './view-keys'
import type { Marker, PanelModel } from './types'
import type { VoxelShell } from './voxel-shell'
import ViewMarkers from './ViewMarkers.vue'

type Vec3 = [number, number, number]

const props = defineProps<{
  voxel: VoxelShell
  /** The engine's id of the panel's canvas. */
  id: number
  panel: PanelModel
  /** What the view shows when drawn: its variable at its time (`field:ged@3`). */
  drawnKey: string
  range: [number, number]
  /** The slice (`z:40`), or in 3D the clip (`3d:z:40:below`), as the shell reports it. */
  slice: string
  /** The camera of the 2D slices the panels share. */
  camera: CameraLink
  /** The orbit of the 3D view the panels share; none for a flat store. */
  orbit?: OrbitLink | undefined
  /** The box of the store's grid, um. */
  box: Box3
  /** What the canvas shows, in words (its accessible name). */
  description: string
  /** The pinned points, by number. */
  pins: Pin[]
  /** The number of the point highlighted. */
  highlight?: number | undefined
  /** The probe's point in another panel, um: marked here. */
  cursor?: readonly number[] | undefined
}>()

const emit = defineEmits<{
  /** On the screen: `key` in `range` (`lo,hi`) on `slice`, in the scale `scale`. */
  drawn: [key: string, range: string, slice: string, scale: 'log' | 'linear']
  /** The probe's point of the slice's picture, um (slice/plane.ts `fromPicture`); none: away. */
  hover: [um: [number, number] | null]
  /** The probe in the 3D view: what was picked (none: nothing, or away) in the view of `time`. */
  pick: [picked: VoxelPick | null, time: number]
  /** A click on the slice: its picture's point, um. */
  pin: [um: [number, number]]
  /** A click in the 3D view: what the engine picked there (none: nothing). */
  pin3d: [picked: VoxelPick | undefined]
  /** A click on the marker of point `n`. */
  unpin: [n: number]
  /** The pointer is over the marker of point `n`; undefined: it left it. */
  highlight: [n: number | undefined]
}>()

/** The panel's view of the engine. */
const view = computed(() => props.voxel.viewOf(props.panel))
const canvas = ref<HTMLCanvasElement>()
/** The id of the hint of the canvas's controls, which a screen reader reads with it. */
const hintId = useId()
/** This canvas, as the camera links know it. */
const self = {}
/** The 2D view under the shared camera: the engine places the picture the same way. */
const view2d = new View()
view2d.setBounds(planeBounds(props.box, view.value.axis))
let observer: ResizeObserver | undefined
let offFrame: (() => void) | undefined
let offCamera: (() => void) | undefined
/** What was told drawn last (`key range slice scale`). */
let told = ''
/** What a pick saw drawn in the last frame (the engine's `pickable`). */
let pickable = ''

const is3d = () => view.value.view !== 'slice'

/** The markers of the pinned points, CSS px of the canvas. */
const markers = shallowRef<Marker[]>([])
/** The marker of the probe of another panel, CSS px of the canvas. */
const cursorMarker = shallowRef<[number, number]>()
/**
 * A point within this of the slice's plane or the clip's box (um) lies on it: half the URL's 0.1.
 */
const ON_PLANE = 0.05 + 1e-9
/**
 * The marker's radius as a target, CSS px: its badge with some room for a mouse, a fingertip for
 * a touch.
 */
const MARKER_HIT = 10
const MARKER_TOUCH = 20
/** A marker is behind what the view shows when that is nearer by more than these px. */
const BEHIND_PX = 8
/** The markers' look behind what the view shows follows a changing view this often, ms. */
const BEHIND_MS = 200
/** Behind what the 3D view shows, by the key of the point (`pinKey`): the last look at each. */
let behind = new Map<string, boolean>()
/** What the markers were placed for last (the view, the canvas, the points), in a word. */
let placed = ''

/** The canvas's size, CSS px. */
function size(): [number, number] {
  const c = canvas.value
  return c ? [c.clientWidth, c.clientHeight] : [0, 0]
}

/** The canvas follows its size on the screen, in device px; the views their aspect. */
function resize(): void {
  const c = canvas.value
  if (!c) return
  const dpr = window.devicePixelRatio || 1
  const [w, h] = size()
  view2d.setSize({ width: w, height: h, dpr })
  const width = Math.max(1, Math.round(w * dpr))
  const height = Math.max(1, Math.round(h * dpr))
  if (c.width !== width || c.height !== height) {
    c.width = width
    c.height = height
    props.voxel.engine.value?.invalidate()
  }
  if (is3d() && w > 0 && h > 0) props.orbit?.resize(w / h, self)
  // the slice's picture under a resting mouse moved with the size (a panel removed or added)
  else if (!is3d() && mouse) hover(mouse)
}

/**
 * Tells `drawn` once the engine shows the view whole, and each time that changes: after every
 * frame, the engine asked only when there is something new to tell.
 */
function report(): void {
  // what a pick sees was drawn, or is no longer (the tubes, made after the first picture; the
  // iso-surfaces of a new time): what lies under a resting pointer may have changed
  const seen = props.voxel.engine.value?.pickable(props.id) ?? ''
  if (seen !== pickable) {
    pickable = seen
    pickAgain()
  }
  // the view as the frame had it: a panel's hold for its sample ends with the time, which no
  // computed sees
  const shown = props.voxel.viewOf(props.panel)
  placeMarkers(shown)
  const range = `${String(props.range[0])},${String(props.range[1])}`
  const scale = shown.log ? 'log' : 'linear'
  const now = `${props.drawnKey} ${range} ${props.slice} ${scale}`
  if (now === told || !props.voxel.engine.value?.shows(props.id, shown)) return
  told = now
  emit('drawn', props.drawnKey, range, props.slice, scale)
  // what lies under a resting mouse may have changed with it (the iso-surfaces of a new time)
  pickAgain()
}

onMounted(() => {
  const c = canvas.value
  if (!c) return
  resize()
  const shared = props.camera.current
  if (shared) view2d.setCamera(shared)
  offCamera = props.camera.on((camera, from) => {
    if (from !== self) {
      view2d.setCamera(camera)
      // another panel moved the view under this one's resting mouse
      if (!is3d() && mouse) hover(mouse)
    }
  })
  props.voxel.attach(props.id, c)
  offFrame = props.voxel.onFrame(report)
  observer = new ResizeObserver(resize)
  observer.observe(c)
})

onBeforeUnmount(() => {
  picks.clear()
  occlusion.cancel()
  clearTimeout(pending)
  alive = false
  letGo()
  observer?.disconnect()
  offFrame?.()
  offCamera?.()
  props.voxel.detach(props.id)
})

// another axis: its plane's picture, fitted (the shell fits every panel to a new axis)
watch(
  () => view.value.axis,
  (axis) => {
    view2d.setBounds(planeBounds(props.box, axis))
    const shared = props.camera.current
    if (shared) view2d.setCamera(shared)
  },
)
// into the 3D view: its default view fits this canvas's aspect
watch(is3d, (on) => {
  if (!on) {
    picks.clear()
    letGo()
    return
  }
  resize()
  // the 3D view's probe is no point of the slice
  emit('hover', null)
  pickAgain()
})
// the 3D view changed under a resting mouse (it turned, another time, mode, clip or levels): what
// lies there now
watch(view, pickAgain)
// a drag of the 3D view ended (in any panel): what lies under the probe in the view it turned to
watch(props.voxel.turning, (on) => {
  if (!on) pickAgain()
})
// the points and the probe's point of another panel: placed at once, not with the next frame
watch([() => props.pins, () => props.cursor], () => {
  placeMarkers()
})

/** The point `um` of a pin or the probe as a point of the grid: a flat store's on its layer. */
function gridPoint(um: readonly number[], shown: PanelView): Vec3 {
  return [um[0] ?? NaN, um[1] ?? NaN, um.length > 2 ? (um[2] ?? NaN) : shown.slicePos]
}

/**
 * Whether the point `um` is off what the view shows of it: off the slice's plane, or in the part
 * the clip removes in the 3D view. A flat store's 2D point is on its one layer.
 */
function offOf(um: readonly number[], shown: PanelView): boolean {
  if (um.length < 3) return false
  if (shown.view === 'slice') return Math.abs((um[shown.axis] ?? NaN) - shown.slicePos) > ON_PLANE
  const clip = shown.clip
  if (!clip) return false
  return [0, 1, 2].some(
    (a) =>
      (um[a] ?? NaN) < (clip.min[a] ?? 0) - ON_PLANE ||
      (um[a] ?? NaN) > (clip.max[a] ?? 0) + ON_PLANE,
  )
}

/**
 * The markers where the engine projects the points in the view it draws now, and the probe's
 * point of another panel. In the 3D view, a change of the view (or of the points) asks for a
 * look behind what it shows.
 */
function placeMarkers(shown = props.voxel.viewOf(props.panel)): void {
  const e = props.voxel.engine.value
  const [w, h] = size()
  const next: Marker[] = []
  if (e) {
    for (const p of props.pins) {
      const at = e.screenOf(props.id, shown, gridPoint(p.um, shown))
      if (!at) continue
      next.push({
        n: p.n,
        at,
        off: offOf(p.um, shown),
        behind: shown.view !== 'slice' && behind.get(pinKey(p)) === true,
      })
    }
  }
  const same =
    next.length === markers.value.length &&
    next.every((m, k) => {
      const o = markers.value[k]
      return (
        o?.n === m.n &&
        o.at[0] === m.at[0] &&
        o.at[1] === m.at[1] &&
        o.off === m.off &&
        o.behind === m.behind
      )
    })
  if (!same) markers.value = next
  const c =
    e && props.cursor ? e.screenOf(props.id, shown, gridPoint(props.cursor, shown)) : undefined
  if (c?.[0] !== cursorMarker.value?.[0] || c?.[1] !== cursorMarker.value?.[1])
    cursorMarker.value = c
  if (shown.view === 'slice' || props.pins.length === 0) return
  // what the looks behind depend on: the view, what a pick sees, the canvas, the points
  const now = [
    JSON.stringify(shown.orbit ?? null),
    shown.view,
    shown.time,
    JSON.stringify(shown.clip ?? null),
    pickable,
    w,
    h,
    props.pins.map(pinKey).join(';'),
  ].join(' ')
  if (now === placed) return
  placed = now
  occlusion()
}

/**
 * Whether each marker is behind what the 3D view shows: a pick at its pixel, the engine's picks
 * one at a time, nearer than its point by more than BEHIND_PX. One look at a time; the view
 * changed meanwhile, one more (the throttle's).
 */
const occlusion = throttle(() => {
  void lookAll()
}, BEHIND_MS)
let looking = false
let alive = true

async function lookAll(): Promise<void> {
  const e = props.voxel.engine.value
  if (looking || !e || !is3d()) {
    if (looking) placed = ''
    return
  }
  looking = true
  try {
    const shown = props.voxel.viewOf(props.panel)
    const [w, h] = size()
    const pins = props.pins
    const next = await lookBehind(
      pins.map(pinKey),
      behind,
      async (k) => {
        const um = gridPoint(pins[k]?.um ?? [0, 0, 0], shown)
        const at = e.screenOf(props.id, shown, um)
        if (!at || at[0] < 0 || at[1] < 0 || at[0] >= w || at[1] >= h) return undefined
        // after the probe's and a click's picks: they wait for one look at most
        const seen = await e.pick(props.id, shown, at[0], at[1], true)
        if (!seen) return false
        const ahead =
          (um[0] - seen.um[0]) * seen.ray[0] +
          (um[1] - seen.um[1]) * seen.ray[1] +
          (um[2] - seen.um[2]) * seen.ray[2]
        // `reach` is two px at its depth
        return ahead > (BEHIND_PX * seen.reach) / 2
      },
      // other points meanwhile, or the view gone: the look of these ends, the points not looked
      // at keep their state (the new points' look is asked for)
      () => !alive || props.pins !== pins,
    )
    if (!alive) return
    behind = next
  } catch {
    // a pick which failed (the engine counts it): the markers stay as they were
  } finally {
    looking = false
  }
  placeMarkers()
}

/** The user moved the 2D view here: the others follow. */
function moved2d(): void {
  props.camera.set(view2d.getCamera(), self)
}

/** Fits the view: the plane's whole picture, or the default view of the 3D view. */
function fit(): void {
  if (is3d()) {
    props.orbit?.reset()
    return
  }
  view2d.fit()
  moved2d()
  if (mouse) hover(mouse)
}

// The pointer: a drag pans the slice, or turns (pans with Shift or the right button) the orbit;
// the wheel zooms.
let press:
  { id: number; at: [number, number]; pan: boolean; moved: boolean; turns?: boolean } | undefined
/** CSS px a press may move and still be a tap. */
const TAP_SLOP = 4
/** Where the mouse is over the canvas, CSS px; none: away. */
let mouse: [number, number] | undefined
/** The last click or tap that may become a double one, and the pin it holds back. */
let lastTap: { time: number; at: [number, number] } | undefined
let pending: ReturnType<typeof setTimeout> | undefined

/** The number of the marker within `radius` of `at` (CSS px), the nearest one, if any. */
function markerAt(at: [number, number], radius = MARKER_HIT): number | undefined {
  let best: number | undefined
  let bestDistance = radius
  for (const m of markers.value) {
    // a marker hidden behind what the view shows is none to click
    if (m.behind) continue
    const d = Math.hypot(m.at[0] - at[0], m.at[1] - at[1])
    if (d <= bestDistance) {
      best = m.n
      bestDistance = d
    }
  }
  return best
}

/** The marker under the mouse, which it highlights. */
const overMarker = ref<number>()
function hoverMarker(n: number | undefined): void {
  if (n === overMarker.value) return
  overMarker.value = n
  emit('highlight', n)
}

/**
 * A click or a tap without moving at `at`, at `now` (the event's time stamp): on a marker, it
 * removes its point (a tap highlights it first); else it pins the point there: on the slice at
 * once (a double click pins and removes it again, as the FEM viewer's slices), in the 3D view what
 * the engine picks there now, once no second click follows (a double click fits the view).
 */
function clicked(at: [number, number], touch: boolean, now: number): void {
  const near = touch ? DOUBLE_SLOP.touch : DOUBLE_SLOP.mouse
  const double =
    lastTap !== undefined &&
    now - lastTap.time <= DOUBLE_MS &&
    Math.hypot(at[0] - lastTap.at[0], at[1] - lastTap.at[1]) <= near
  clearTimeout(pending)
  pending = undefined
  lastTap = undefined
  if (double && is3d()) return
  const n = markerAt(at, touch ? MARKER_TOUCH : MARKER_HIT)
  if (n !== undefined) {
    if (!touch || n === props.highlight) {
      emit('unpin', n)
      hoverMarker(undefined)
    } else {
      overMarker.value = n
      emit('highlight', n)
    }
    return
  }
  // a tap elsewhere ends the highlight of a tap on a marker, in whichever panel it was: on the
  // slice at once, in 3D once it pins (the first tap of a double tap ends nothing)
  const endHighlight = (): void => {
    if (touch && props.highlight !== undefined) {
      overMarker.value = undefined
      emit('highlight', undefined)
    }
  }
  if (!is3d()) {
    endHighlight()
    emit('pin', view2d.toUm(at))
    return
  }
  lastTap = { time: now, at }
  const e = props.voxel.engine.value
  // the point is read at once, in the view clicked on, and pinned once no second click follows
  const picked = e
    ? e.pick(props.id, props.voxel.viewOf(props.panel), at[0], at[1]).catch(() => undefined)
    : Promise.resolve(undefined)
  pending = setTimeout(() => {
    pending = undefined
    lastTap = undefined
    void picked.then((p) => {
      if (!alive || !is3d()) return
      endHighlight()
      emit('pin3d', p)
    })
  }, DOUBLE_MS)
}

/** This panel lets go of the shell's tap and turn it holds (it leaves the 3D view, or the page). */
function letGo(): void {
  props.voxel.untap(props.id)
  if (press?.turns) props.voxel.turn(false)
  press = undefined
}

/**
 * The 3D view's picks: run one at a time, the latest position winning; told with the time of the
 * view they were picked in, while the view is 3D.
 */
const picks = new PickQueue<{ picked: VoxelPick | undefined; time: number } | undefined>(
  async ([x, y]) => {
    const e = props.voxel.engine.value
    if (!e || !is3d()) return undefined
    const shown = props.voxel.viewOf(props.panel)
    return { picked: await e.pick(props.id, shown, x, y), time: shown.time }
  },
  (result) => {
    if (!is3d()) return
    // a pick which failed: nothing picked, at the time shown
    if (result) emit('pick', result.picked ?? null, result.time)
    else emit('pick', null, view.value.time)
  },
)

/** The probe at `at` (CSS px): the slice's point, or in the 3D view a pick; none: away. */
function hover(at: [number, number] | undefined): void {
  if (!is3d()) {
    emit('hover', at ? view2d.toUm(at) : null)
    return
  }
  if (at) {
    picks.ask(at)
    return
  }
  picks.clear()
  emit('pick', null, view.value.time)
}

/**
 * The 3D view's pick again under a resting mouse, or where the panels' last tap was, in this
 * panel (not while a drag turns the view).
 */
function pickAgain(): void {
  if (!is3d() || props.voxel.turning.value) return
  const at = mouse ?? props.voxel.tapOf(props.id)
  if (at) picks.ask(at)
}

function point(event: PointerEvent | WheelEvent): [number, number] {
  const r = canvas.value?.getBoundingClientRect()
  return [event.clientX - (r?.left ?? 0), event.clientY - (r?.top ?? 0)]
}

function onPointerDown(event: PointerEvent): void {
  if (event.button !== 0 && event.button !== 2) return
  canvas.value?.setPointerCapture(event.pointerId)
  const at = point(event)
  press = { id: event.pointerId, at, pan: event.button === 2 || event.shiftKey, moved: false }
}

function onPointerMove(event: PointerEvent): void {
  const at = point(event)
  if (event.pointerType === 'mouse') {
    mouse = at
    // the mouse probes: a tap's point no longer
    props.voxel.untap()
  }
  if (press?.id !== event.pointerId) {
    if (event.pointerType === 'mouse') {
      hover(at)
      hoverMarker(markerAt(at))
    }
    return
  }
  const [dx, dy] = [at[0] - press.at[0], at[1] - press.at[1]]
  if (!press.moved && Math.hypot(dx, dy) <= TAP_SLOP) return
  press.moved = true
  press.at = at
  if (!is3d()) {
    view2d.panBy(dx, dy)
    moved2d()
    if (event.pointerType === 'mouse') hover(at)
    return
  }
  const orbit = props.orbit
  const o = orbit?.current
  if (!orbit || !o) return
  if (!press.turns) {
    press.turns = true
    props.voxel.turn(true)
  }
  orbit.set(press.pan ? panBy(o, dx, dy, size()[1]) : orbitBy(o, dx, dy), self)
}

function onPointerUp(event: PointerEvent): void {
  if (press?.id !== event.pointerId) return
  const { moved, pan } = press
  const at = point(event)
  // the drag's turn ends: the panels pick again where the probe is (the shell's `turning`)
  if (press.turns) props.voxel.turn(false)
  press = undefined
  if (!moved && !pan && event.button === 0)
    clicked(at, event.pointerType !== 'mouse', event.timeStamp)
  if (event.pointerType !== 'mouse') {
    // a touch has no hover: the probe reads where it tapped, the panels' one tap
    if (!moved) {
      if (is3d()) props.voxel.tap(props.id, at)
      hover(at)
    }
    return
  }
  // a drag let go of beyond the canvas (it held the pointer): the mouse is away
  const [w, h] = size()
  if (at[0] < 0 || at[1] < 0 || at[0] > w || at[1] > h) {
    mouse = undefined
    hover(undefined)
    return
  }
  // the 3D view turned under it: what lies there now
  if (moved && is3d()) hover(at)
}

function onPointerCancel(event: PointerEvent): void {
  if (press?.id !== event.pointerId) return
  if (press.turns) props.voxel.turn(false)
  press = undefined
}

function onLeave(event: PointerEvent): void {
  if (event.pointerType !== 'mouse') return
  mouse = undefined
  if (!press) hover(undefined)
  hoverMarker(undefined)
}

function onWheel(event: WheelEvent): void {
  event.preventDefault()
  // pixels, lines or pages of scroll alike: a notch of a wheel is about 100 px
  const scale = event.deltaMode === 1 ? 33 : event.deltaMode === 2 ? 800 : 1
  const factor = Math.exp((-event.deltaY * scale) / 500)
  if (!is3d()) {
    mouse = point(event)
    view2d.zoomAt(mouse, factor)
    moved2d()
    hover(mouse)
    return
  }
  const orbit = props.orbit
  const o = orbit?.current
  if (orbit && o) orbit.set(zoomBy(o, factor, props.box), self)
  mouse = point(event)
  props.voxel.untap()
  hover(mouse)
}

/**
 * The keys of the focused canvas (view-keys.ts): the arrows pan the slice, or turn the 3D view
 * (with Shift pan it), + and - zoom about the centre, Home and 0 fit the view.
 */
function onKey(event: KeyboardEvent): void {
  const key = viewKey(event)
  if (!key) return
  event.preventDefault()
  if (key.kind === 'fit') {
    fit()
    return
  }
  const [w, h] = size()
  if (!is3d()) {
    if (key.kind === 'zoom') view2d.zoomAt([w / 2, h / 2], key.factor)
    else {
      const step = panStep(w, h)
      view2d.panBy(key.by[0] * step, key.by[1] * step)
    }
    moved2d()
    if (mouse) hover(mouse)
    return
  }
  const orbit = props.orbit
  const o = orbit?.current
  if (!orbit || !o) return
  if (key.kind === 'zoom') orbit.set(zoomBy(o, key.factor, props.box), self)
  else {
    const [dx, dy] = [key.by[0] * KEY_PX, key.by[1] * KEY_PX]
    orbit.set(key.shift ? panBy(o, dx, dy, h) : orbitBy(o, dx, dy), self)
  }
  if (mouse) hover(mouse)
}
</script>

<template>
  <div class="voxel-view">
    <canvas
      ref="canvas"
      role="img"
      tabindex="0"
      :aria-label="description"
      :aria-describedby="hintId"
      :aria-keyshortcuts="view.view === 'slice' ? KEYS_2D : KEYS_3D"
      :class="{ 'over-marker': overMarker !== undefined }"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @pointercancel="onPointerCancel"
      @pointerleave="onLeave"
      @wheel="onWheel"
      @dblclick="fit"
      @keydown="onKey"
      @contextmenu.prevent
    ></canvas>
    <ViewMarkers :markers="markers" :highlight="highlight" :cursor="cursorMarker" />
    <p v-if="view.view === 'slice'" :id="hintId" class="hint">
      Drag to pan, the wheel to zoom, a double click to fit; click to pin a point. Keys: the arrows
      pan, + and - zoom, Home or 0 fits.
    </p>
    <p v-else :id="hintId" class="hint">
      Drag to turn, right drag or Shift and drag to pan, the wheel to zoom, a double click to reset;
      click to pin a point. Keys: the arrows turn, Shift and the arrows pan, + and - zoom, Home or 0
      resets.
    </p>
  </div>
</template>

<style scoped>
.voxel-view {
  position: relative;
  overflow: hidden;
  width: 100%;
  height: 100%;
}

canvas {
  display: block;
  width: 100%;
  height: 100%;
  cursor: grab;
  touch-action: none;
}

canvas:active {
  cursor: grabbing;
}

canvas.over-marker {
  cursor: pointer;
}

/* the keys move the view of the focused canvas: its ring inside it, the panel clips outside */
canvas:focus-visible {
  outline: 2px solid var(--_accent);
  outline-offset: -2px;
}

.hint {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}
</style>
