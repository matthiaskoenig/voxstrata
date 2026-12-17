<!--
  The viewer: `<voxstrata-viewer result="<url>" slide="<url>" vars="S,P" pins="x,y;x,y" slice="z:150"
  time="960" view="3d">` (element.ts), and the app's page (main.ts, with `?result=`, `?slide=`,
  `?vars=`, `?pins=`, `?slice=`, `?time=` and those of the 3D view, `?view=`, `?mode=`, `?cam=`,
  `?clip=`, `?side=`, `?iso=` and its vessel trees `?trees=`, `?vop=`, `?wtrees=`, and of the
  perfusion, `?plines=`, `?arrows=` and `?aop=`; of a voxel store's panels `?flines=`, `?vstyle=`
  and `?vcolour=`). It opens the store at `result` by what it is
  (openResult) and shows a result/4 store or a result/5 store of the voxel engine (its atlas on the
  GPU of `budget` MiB), a 3D one on its slice or in 3D; without one, or when it cannot be opened,
  it asks for a store's URL or its local folder. With `store="<server root>"` (`?store=`) it lists
  the stores and runs of `voxstrata serve` there (ServerStores.vue), whose links open a store; the
  address of one store there opens that store. With `live="<url>"` it runs the
  demo of the bundle at that URL (the HCC voxel study with `scene="hcc"`, or a lobule in 2D or a 3D slab with
  `scene="slab3d"` or `"slab3d150"`) and shows its frames as they are computed (LiveViewer.vue,
  the live pages docs/demo/hcc and docs/demo/lobule). The variables shown, the pinned points, the slice, the time, the
  3D view and the session's choices (looping, edges, each variable's colormap and range mode) stay
  as stores open and runs start.
-->
<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  provide,
  reactive,
  ref,
  shallowRef,
  useHost,
  watch,
} from 'vue'
import type { LiveRun } from './live/run'
import { openResult } from './source/open'
import { setToken, tokenFor, TokenRefused } from './source/token'
import { openCurrent } from './source/updates'
import type { ResultSource, StoreLocation } from './source/types'
import LiveViewer from './ui/LiveViewer.vue'
import ResultViewer from './ui/ResultViewer.vue'
import ServerStores from './ui/ServerStores.vue'
import ViewerMark from './ui/ViewerMark.vue'
import { createSession, SESSION } from './ui/session'
import type { ViewerStatus } from './ui/types'

const props = defineProps<{
  /** The URL of a store (`result.zarr`), relative to the page. */
  result?: string
  /**
   * The root of a server, `voxstrata serve` (`http://127.0.0.1:8787/`): its stores and runs are
   * listed; the URL of one of its stores opens that store, as `result` does.
   */
  store?: string
  /** The URL of the slide pyramid (OME-Zarr) under a result of a slide scene. */
  slide?: string
  /** The GPU atlas's budget of a voxel store's panels, MiB (`512`); else 256. */
  budget?: string
  /** The variables shown, a panel each (`S,protein`); else the first. */
  vars?: string
  /** The pinned points, um (`x1,y1;x2,y2`; `x1,y1,z1;...` in 3D). */
  pins?: string
  /** The slice of a 3D result (`z:150`, um); else z at mid-height. */
  slice?: string
  /** The time shown, s (`960`): the nearest output time; else the first. */
  time?: string
  /** The panels' view of a 3D result: `3d`, else the 2D slice (`3d;2d`: each panel's). */
  view?: string
  /** The panels' mode of the 3D view: `cutaway`, `iso` or `volume` (`cutaway;volume`). */
  mode?: string
  /**
   * The camera of the 3D view (`tx,ty,tz,yaw,pitch,distance`, um and degrees); else the default.
   */
  cam?: string
  /** The clip of the 3D view by the slice's plane: `on` (else) or `off`. */
  clip?: string
  /** The side of the plane the clip of the 3D view keeps: `below` (else) or `above`. */
  side?: string
  /** The levels of the iso-surfaces of the 3D view's panels (iso.ts: `1.5,,off;,,`). */
  iso?: string
  /** The perfusion: the pressure lines (`1`: on), the flow arrows (`1`), their opacity (0 to 1). */
  plines?: string
  arrows?: string
  aop?: string
  vectors?: string
  /** The vessel trees shown in the 3D view (`A,V`; `none`), and their opacity (`0.5`). */
  trees?: string
  vop?: string
  wtrees?: string
  /** The panels' edges (`1;0`) and tag outlines (`wall;none`), in the panels' order. */
  edges?: string
  tags?: string
  /**
   * The panels' flow lines (`1;;1`), how they draw their vessels (`tubes;off;lines`) and colour
   * them (`;tree`), in the panels' order.
   */
  flines?: string
  vstyle?: string
  vcolour?: string
  /** `light` or `dark`: the scheme by name; otherwise the page's. */
  theme?: string
  /** `1`: playback starts by itself once the store has two output times (not live). */
  autoplay?: string
  /** The URL of the live bundle of the demo (`./` on its page): live mode. */
  live?: string
  /** Live mode: the kernel workers at first, else the machine's cores but one. */
  workers?: string
  /** Live mode: the scene of the demo, `hcc` (voxel study), `slab3d` or `slab3d150` (a 3D slab); else the 2D lobule. */
  scene?: string
}>()

const host = useHost() as (HTMLElement & { liveRun?: LiveRun }) | null
/** The live run, on the element for the tests and a curious reader. */
function exposeRun(run: LiveRun): void {
  if (host) host.liveRun = run
}

const emit = defineEmits<{
  /** A store was opened from the viewer's own form: its URL. */
  open: [url: string]
  /** The user changed the variables shown: as `vars` takes them. */
  vars: [vars: string]
  /** The user changed the pinned points: as `pins` takes them. */
  pins: [pins: string]
  /** The user moved the slice: as `slice` takes it. */
  slice: [slice: string]
  /** The user moved the time: as `time` takes it. */
  time: [time: string]
  /** The user chose the view, the mode of the 3D view, its clip or its side, or moved its
   * camera: as `view`, `mode`, `clip`, `side` and `cam` take them. */
  view: [view: string]
  mode: [mode: string]
  cam: [cam: string]
  clip: [clip: string]
  side: [side: string]
  /** The user set the levels of the iso-surfaces, as `iso` takes them. */
  iso: [iso: string]
  /** The user switched the pressure lines or the flow arrows, or set the arrows' opacity. */
  plines: [plines: string]
  arrows: [arrows: string]
  aop: [aop: string]
  vectors: [value: string]
  /** The user chose the vessel trees shown or their opacity, as `trees` and `vop` take them. */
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
  /** Live mode: the user chose another scene, as `scene` takes it (empty: the 2D lobule). */
  scene: [scene: string]
}>()

// looping, the edges and each variable's colormap and range mode, kept as stores open and runs
// start
provide(SESSION, createSession())

/** The variables shown now: kept when another store opens, or another run starts. */
const vars = ref(props.vars)
watch(
  () => props.vars,
  (next) => (vars.value = next),
)
function onVars(next: string): void {
  vars.value = next
  emit('vars', next)
}

/** The pinned points now: kept when another store opens, or another run starts. */
const pins = ref(props.pins)
watch(
  () => props.pins,
  (next) => (pins.value = next),
)
function onPins(next: string): void {
  pins.value = next
  emit('pins', next)
}

/** The slice now: kept when another store opens (clamped to its mesh). */
const slice = ref(props.slice)
watch(
  () => props.slice,
  (next) => (slice.value = next),
)
function onSlice(next: string): void {
  slice.value = next
  emit('slice', next)
}

/** The time now, s: kept when another store opens (snapped to its output times). */
const time = ref(props.time)
watch(
  () => props.time,
  (next) => (time.value = next),
)
function onTime(next: string): void {
  time.value = next
  emit('time', next)
}

/**
 * The 3D view now: kept when another store opens (a 2D one has none), but for its camera, which
 * is of its mesh, and its iso levels, which are of its values.
 */
const view = ref(props.view)
const mode = ref(props.mode)
const cam = ref(props.cam)
const clip = ref(props.clip)
const side = ref(props.side)
const iso = ref(props.iso)
/** The tag outlines of each panel now: of this store's tags, forgotten when another opens. */
const tags = ref(props.tags)
watch(
  () => props.view,
  (next) => (view.value = next),
)
watch(
  () => props.mode,
  (next) => (mode.value = next),
)
watch(
  () => props.clip,
  (next) => (clip.value = next),
)
watch(
  () => props.side,
  (next) => (side.value = next),
)
function onView(next: string): void {
  view.value = next
  emit('view', next)
}
function onMode(next: string): void {
  mode.value = next
  emit('mode', next)
}
function onCam(next: string): void {
  cam.value = next
  emit('cam', next)
}
function onClip(next: string): void {
  clip.value = next
  emit('clip', next)
}
function onSide(next: string): void {
  side.value = next
  emit('side', next)
}
function onIso(next: string): void {
  iso.value = next
  emit('iso', next)
}
function onTags(next: string): void {
  tags.value = next
  emit('tags', next)
}
/**
 * The perfusion drawn, the edges, the vessel trees shown and how the panels draw them
 * (panel-view.ts, flow-view.ts, vessels.ts): kept as stores open and runs start, each as its
 * attribute and its event take it. The tag outlines are not: they are of one store's tags.
 */
const KEPT = [
  'vectors',
  'plines',
  'arrows',
  'aop',
  'trees',
  'vop',
  'wtrees',
  'edges',
  'flines',
  'vstyle',
  'vcolour',
] as const
type Kept = (typeof KEPT)[number]
const kept = reactive<Record<Kept, string | undefined>>(
  Object.fromEntries(KEPT.map((name) => [name, props[name]])) as Record<Kept, string | undefined>,
)
for (const name of KEPT) {
  watch(
    () => props[name],
    (next) => (kept[name] = next),
  )
}
/** The handlers of the viewers' events of `kept`: each kept, and told the page. */
const keep = Object.fromEntries(
  KEPT.map((name) => [
    name,
    (next: string) => {
      kept[name] = next
      ;(emit as (event: Kept, value: string) => void)(name, next)
    },
  ]),
)

/** Whether `href` is the address of a store (its `result.zarr`), not of a server's root. */
function isStore(href: string): boolean {
  try {
    return /\/result\.zarr\/?$/.test(new URL(href, location.href).pathname)
  } catch {
    return false
  }
}
/** The server whose stores and runs are listed, where no store is asked for. */
const server = computed(() =>
  props.store && !props.result && !isStore(props.store) ? props.store : undefined,
)
/** One more on every listing of the server, also after a token is typed: what it is keyed by. */
const serverKey = ref(0)
/** The store asked for: `result`, else a store's address given as `store`. */
const asked = props.result ?? (props.store && isStore(props.store) ? props.store : undefined)
const url = ref(asked ?? '')
/** The local folder opened from the form, which has no URL: open instead of `url` while set. */
const folder = shallowRef<FileSystemDirectoryHandle>()
/** The text of the form's URL field. */
const typed = ref(asked ?? '')
/** One more on every opening, also of the same URL again (a retry): what the viewer is keyed by. */
const generation = ref(0)
/** What is of a store's mesh, values or tags: the camera, the iso levels and the outlines. */
type Own = 'cam' | 'iso' | 'tags'
const OWN = ['cam', 'iso', 'tags'] as const
const own: Record<Own, typeof cam> = { cam, iso, tags }
/**
 * What of it the host gave in this task: what comes with another store (the attributes set
 * together, which the element hands over one after the other) is that store's.
 */
const given = new Set<Own>()
/** What of it was forgotten in this task, and the host is to be told once the task is done. */
const forgotten = new Set<Own>()
for (const name of OWN) {
  watch(
    () => props[name],
    (next) => {
      own[name].value = next
      given.add(name)
      // what comes after its store is that store's: nothing forgotten to tell
      forgotten.delete(name)
      setTimeout(() => {
        given.delete(name)
      })
    },
  )
}
watch(
  () => props.result,
  (next) => {
    if ((next ?? '') !== url.value || folder.value) forgetOwn()
    url.value = next ?? ''
    folder.value = undefined
    typed.value = next ?? ''
    generation.value++
  },
)

/**
 * Another store: its mesh and values are others, the camera and the iso levels of the last one
 * are not its (but for what the host gave with it). The host is told at the end of the task,
 * unless its own came with the store meanwhile.
 */
function forgetOwn(): void {
  for (const name of OWN) {
    if (!own[name].value || given.has(name)) continue
    own[name].value = undefined
    forgotten.add(name)
    queueMicrotask(() => {
      if (forgotten.has(name)) (emit as (event: Own, value: string) => void)(name, '')
      forgotten.delete(name)
    })
  }
}

/**
 * What the viewer is keyed by: the opening, and of a voxel store the budget of its atlas, which
 * the GPU's atlas is made with: another budget makes the viewer again on the store opened, at the
 * view the attributes say.
 */
const viewerKey = computed(() =>
  source.value?.kind === 'voxel'
    ? `${String(generation.value)}.${String(reopened.value)}/${props.budget ?? ''}`
    : `${String(generation.value)}.${String(reopened.value)}`,
)
/** How often the server made the store again and it was opened anew (a new viewer each time). */
const reopened = ref(0)
/** The server made the store again under a new generation: show the one opened on its href. */
function reopen(next: ResultSource): void {
  source.value = next
  reopened.value++
  // the address names the generation which is current: a reload opens that
  if (typeof next.href === 'string' && !folder.value) {
    url.value = next.href
    typed.value = next.href
    emit('open', next.href)
  }
}

type Phase = 'empty' | 'opening' | 'ready' | 'error' | 'token' | 'server'
const phase = ref<Phase>('empty')
const source = shallowRef<ResultSource>()
const error = ref('')
/** The origin of the server which asked for a token, the token typed, and whether it was refused. */
const tokenOrigin = ref('')
const tokenTyped = ref('')
const tokenRefused = ref(false)
const tokenField = ref<HTMLInputElement>()
/** The retry with the token typed is under way: the field and its button wait, in their place. */
const tokenBusy = ref(false)
/** What the empty form says after the token's field was left (not an error). */
const notice = ref('')
/** Whether the open now is the retry with the token typed. */
let retrying = false
const status = ref<ViewerStatus>({
  drawn: '',
  drawnRange: '',
  drawnSlice: '',
  drawnScale: '',
  busy: false,
  written: 0,
})

watch(
  generation,
  async (mine) => {
    const next: StoreLocation | undefined = folder.value ?? (url.value || undefined)
    source.value = undefined
    error.value = ''
    notice.value = ''
    const retry = retrying
    retrying = false
    status.value = {
      drawn: '',
      drawnRange: '',
      drawnSlice: '',
      drawnScale: '',
      busy: false,
      written: 0,
    }
    if (!next) {
      phase.value = server.value ? 'server' : 'empty'
      return
    }
    // the retry with a token keeps its form (the field, its focus, its place) until it is done
    phase.value = retry ? 'token' : 'opening'
    // the start of the store's opening, which the first picture's gate counts from
    performance.mark('voxstrata:open')
    try {
      let opened: ResultSource
      if (typeof next === 'string') {
        // a store made again since its address was kept opens on the current generation's
        const found = await openCurrent(next, (request) => fetch(request))
        opened = found.source
        if (mine === generation.value && found.href !== next) {
          url.value = found.href
          typed.value = found.href
          emit('open', found.href)
        }
      } else {
        opened = await openResult(next)
      }
      if (mine !== generation.value) return
      source.value = opened
      phase.value = 'ready'
      tokenBusy.value = false
    } catch (e) {
      if (mine !== generation.value) return
      if (e instanceof TokenRefused) {
        // asked once for the token of the server; a second refusal says so
        tokenOrigin.value = e.origin
        // a token was sent (the one typed, or one of the link: a server which began again)
        tokenRefused.value = retry || tokenFor(e.origin) !== undefined
        if (!retry) tokenTyped.value = ''
        tokenBusy.value = false
        source.value = undefined
        phase.value = 'token'
        // the field is the same element after a refusal: back to it, its text selected
        void nextTick(() => {
          tokenField.value?.focus()
          tokenField.value?.select()
        })
        return
      }
      tokenBusy.value = false
      fail(e instanceof Error ? e.message : String(e))
    }
  },
  { immediate: true },
)

// a voxel store's probe reads through workers of its own: they end with the store shown
watch(source, (_, before) => {
  if (before?.kind === 'voxel') before.close()
})
onBeforeUnmount(() => {
  if (source.value?.kind === 'voxel') source.value.close()
})

/** A message as a sentence: the sources write theirs to be quoted after a colon. */
function sentence(message: string): string {
  const text = message.charAt(0).toUpperCase() + message.slice(1)
  return /[.!?]$/.test(text) ? text : `${text}.`
}

function fail(message: string): void {
  error.value = sentence(message)
  phase.value = 'error'
  source.value = undefined
}

/** Opens the store again with the token typed (once); a server's list, lists it again. */
function submitToken(): void {
  const token = tokenTyped.value.trim()
  if (!token) return
  setToken(tokenOrigin.value, token)
  tokenBusy.value = true
  if (listing.value) {
    // the list is read again behind the field, which stays until it answers
    serverRetry = true
    serverKey.value++
    return
  }
  retrying = true
  generation.value++
}

/** The server's list is shown (no store open), or asks for its token. */
const listing = computed(
  () => server.value !== undefined && !url.value && !folder.value && phase.value !== 'opening',
)
/** The address of `store` is no server's: the form opens a store instead. */
const serverFailed = ref(false)
/** Whether the listing now is the retry with the token typed. */
let serverRetry = false
/** The server wants a token for its list: asked once, its refusal said after a retry. */
function onServerToken(origin: string): void {
  tokenOrigin.value = origin
  tokenRefused.value = serverRetry || tokenFor(origin) !== undefined
  if (!serverRetry) tokenTyped.value = ''
  serverRetry = false
  tokenBusy.value = false
  phase.value = 'token'
  void nextTick(() => {
    tokenField.value?.focus()
    tokenField.value?.select()
  })
}
/** The server's list answered: it shows. */
function onServerReady(): void {
  serverRetry = false
  tokenBusy.value = false
  tokenRefused.value = false
  phase.value = 'server'
}

/** Leaves the token's field: the open stays undone, and says why. */
function cancelToken(): void {
  tokenTyped.value = ''
  tokenRefused.value = false
  tokenBusy.value = false
  source.value = undefined
  error.value = ''
  notice.value = listing.value
    ? `Not listed: the server at ${tokenOrigin.value} wants a token.`
    : `Not opened: the server at ${tokenOrigin.value} wants a token.`
  phase.value = 'empty'
}

/** Opens the URL of the form: again, if it is the one open or failed. */
function submit(): void {
  const next = typed.value.trim()
  if (!next) return
  notice.value = ''
  if (next !== url.value || folder.value) forgetOwn()
  url.value = next
  folder.value = undefined
  generation.value++
  emit('open', next)
}

/** The browser's folder picker (File System Access: Chrome and Edge), where it has one. */
const pickFolder = (
  globalThis as { showDirectoryPicker?: () => Promise<FileSystemDirectoryHandle> }
).showDirectoryPicker?.bind(globalThis)
/** Opens a store from a local folder: one of many gigabytes, without a server. */
async function openFolder(): Promise<void> {
  if (!pickFolder) return
  let picked: FileSystemDirectoryHandle
  try {
    picked = await pickFolder()
  } catch (e) {
    // the picker closed without a folder
    if (e instanceof Error && e.name === 'AbortError') return
    fail(e instanceof Error ? e.message : String(e))
    return
  }
  forgetOwn()
  folder.value = picked
  generation.value++
}

const busy = computed(() => (status.value.busy || phase.value === 'opening' ? 'true' : 'false'))
const isLive = props.live !== undefined
const state = computed(() => (isLive ? 'live' : phase.value))
</script>

<template>
  <div
    class="viewer"
    :class="{ live: isLive }"
    :data-state="state"
    :data-drawn="status.drawn"
    :data-drawn-range="status.drawnRange"
    :data-drawn-scale="status.drawnScale"
    :data-drawn-slice="status.drawnSlice"
    :data-busy="busy"
    :data-written="status.written"
  >
    <LiveViewer
      v-if="isLive"
      :key="props.scene === 'hcc' ? 'hcc' : 'lobule'"
      :base="props.live ?? ''"
      :workers="props.workers"
      :scene="props.scene"
      :vars="vars"
      :pins="pins"
      :slice="slice"
      :view="view"
      :mode="mode"
      :cam="cam"
      :clip="clip"
      :side="side"
      :iso="iso"
      :tags="tags"
      v-bind="kept"
      @scene="(next) => emit('scene', next)"
      @vars="onVars"
      @pins="onPins"
      @slice="onSlice"
      @view="onView"
      @mode="onMode"
      @cam="onCam"
      @clip="onClip"
      @side="onSide"
      @iso="onIso"
      @tags="onTags"
      v-on="keep"
      @status="(s) => (status = s)"
      @run="exposeRun"
    />
    <ResultViewer
      v-else-if="source"
      :key="viewerKey"
      :source="source"
      :budget="props.budget"
      :slide="props.slide"
      :vars="vars"
      :pins="pins"
      :slice="slice"
      :time="time"
      :view="view"
      :mode="mode"
      :cam="cam"
      :clip="clip"
      :side="side"
      :iso="iso"
      :tags="tags"
      :autoplay="props.autoplay"
      v-bind="kept"
      @vars="onVars"
      @pins="onPins"
      @slice="onSlice"
      @time="onTime"
      @view="onView"
      @mode="onMode"
      @cam="onCam"
      @clip="onClip"
      @side="onSide"
      @iso="onIso"
      @tags="onTags"
      v-on="keep"
      @status="(s) => (status = s)"
      @error="fail"
      @reopen="reopen"
    />
    <div v-else class="empty" :class="{ server: listing && phase !== 'empty' }">
      <div class="brand">
        <ViewerMark />
        <h1>voxstrata viewer</h1>
      </div>
      <p v-if="phase === 'opening'" class="soft">Opening {{ folder?.name ?? url }}…</p>
      <p v-else-if="phase === 'token' && listing" class="soft">
        voxstrata serve at {{ tokenOrigin }} wants a token to list its stores. It printed the token
        when it started, after #token= in the viewer link.
      </p>
      <p v-else-if="phase === 'token'" class="soft">
        voxstrata serve at {{ tokenOrigin }} wants a token to open {{ url }}. It printed the token
        when it started, after #token= in the viewer link.
      </p>
      <p v-else-if="phase === 'error'" class="message" role="alert">{{ error }}</p>
      <p v-else-if="notice" class="soft">{{ notice }}</p>
      <p v-else-if="phase !== 'server'" class="soft">
        Open a result of voxstrata run: the URL of its result.zarr{{
          pickFolder ? ', or its folder' : ''
        }}.
      </p>
      <form
        v-if="phase === 'token'"
        class="open token"
        :aria-busy="tokenBusy ? 'true' : 'false'"
        @submit.prevent="submitToken"
        @keydown.esc="cancelToken"
      >
        <label class="label" for="token">Token for {{ tokenOrigin }}</label>
        <input
          id="token"
          ref="tokenField"
          v-model="tokenTyped"
          class="input"
          type="password"
          name="token"
          autocomplete="off"
          autofocus
          spellcheck="false"
          :disabled="tokenBusy"
        />
        <button type="submit" class="button" :disabled="tokenBusy">Open</button>
        <button type="button" class="button" :disabled="tokenBusy" @click="cancelToken">
          Cancel
        </button>
        <p v-if="tokenRefused" class="message" role="alert">
          The server at {{ tokenOrigin }} refused that token.
        </p>
      </form>
      <ServerStores
        v-if="listing && server && phase !== 'empty'"
        v-show="phase === 'server'"
        :key="serverKey"
        :base="server"
        @token="onServerToken"
        @ready="onServerReady"
        @failed="serverFailed = true"
      />
      <form
        v-if="phase !== 'opening' && phase !== 'token' && (phase !== 'server' || serverFailed)"
        class="open"
        @submit.prevent="submit"
      >
        <input
          v-model="typed"
          class="input"
          type="url"
          placeholder="https://…/result.zarr"
          name="result"
          aria-label="Result URL"
        />
        <button type="submit" class="button">Open</button>
        <button v-if="pickFolder" type="button" class="button" @click="openFolder">
          Open folder
        </button>
      </form>
    </div>
  </div>
</template>

<style src="./theme.css"></style>
<style src="./ui/controls.css"></style>

<style scoped>
.viewer {
  box-sizing: border-box;
  height: 100%;
  min-height: 520px;
  background: var(--_bg);
  color: var(--_fg);
  font-family: var(--_font);
  font-size: var(--_font-size);
  line-height: 1.45;
  -webkit-font-smoothing: antialiased;
}

.empty {
  display: flex;
  flex-direction: column;
  gap: 10px;
  box-sizing: border-box;
  max-width: 560px;
  margin: 0 auto;
  padding: 48px 16px;
}

/* the mark and the name, their centres on one line */
.brand {
  display: flex;
  gap: 10px;
  align-items: center;
}

.empty h1 {
  margin: 0;
  font-size: 18px;
  font-weight: 600;
}

.empty p {
  margin: 0;
  overflow-wrap: anywhere;
}

.soft {
  color: var(--_fg-soft);
}

/* a server's list: wider than the form of one store */
.empty.server {
  max-width: 880px;
}

.message {
  color: var(--_error);
}

.open {
  display: flex;
  gap: 8px;
}

.open.token {
  flex-wrap: wrap;
}

/* the label and the refusal take a line each, the field and its button the one between */
.open.token .label,
.open.token .message {
  flex: 0 0 100%;
}

.open .input {
  flex: 1 1 auto;
  min-width: 0;
}

@container voxstrata-viewer (max-width: 719px) {
  .viewer {
    height: auto;
    min-height: 0;
  }
}

/* the live panel above the viewer: the page scrolls */
@container voxstrata-viewer (max-width: 1099px) {
  .viewer.live {
    height: auto;
    min-height: 0;
  }
}
</style>
