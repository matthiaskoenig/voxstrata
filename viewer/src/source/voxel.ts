// The source of a result/5 store of the voxel engine (docs/methods/voxel/store.md): its images as
// the variables of the FEM viewer, its frame in um, the times written so far and each variable's
// range, all from the store's metadata (voxel/store/open.ts); the engine reads the bricks through
// the source's one opened store. A store a run is still writing grows through `refresh()`. The
// probe reads the value at a point from the bricks on the host (voxel/bricks/host-cache.ts), at
// the finest level written at the time, through decoding workers of the source's own; a time course
// of pinned points reads them at one level for all times, the finest whose reads fit the course
// budget (`COURSE_READS`, docs/viewer.md).
import { BrickCache, voxelAt } from '../../voxel/bricks/host-cache'
import type { PoolWorker } from '../../voxel/bricks/pool'
import { openVoxelStore, type OpenOptions } from '../../voxel/store/open'
import {
  flatAxis,
  imageOf as imageIn,
  type VoxelImage,
  type VoxelMeta,
} from '../../voxel/store/meta'
import type { Box3 } from '../slice/plane'
import { fileTitle } from '../ui/format'
import { totalLabel } from '../ui/totals'
import type { LayerOption } from '../ui/types'
import { IN_MEMORY } from './location'
import type { SourceCaps, StoreLocation, VoxelSource } from './types'

/**
 * The chunk reads of one course load at most: the written times times the distinct bricks of the
 * points at a level, summed over the variables (ruling 9 of the viewer-one plan).
 */
export const COURSE_READS = 2048
/**
 * The times a source's courses read at once, all panels together. The probe shares their decoding
 * workers: a read of its may wait behind the bricks of these times, each time's read of every
 * distinct brick of the points at once (with 8 points in distinct bricks, 32 bricks).
 */
export const COURSE_IN_FLIGHT = 4

/** The images of the imaging: the MRI and the CT. */
const IMAGING = ['mri', 'ct']
/** The images of the perfusion: the pressure and the velocity's components. */
const FLOW = ['pressure', 'velocity_x', 'velocity_y', 'velocity_z']
/** The prefix of the images of the cells (`cells.ged`). */
const CELLS = 'cells.'

type Kind = LayerOption['kind']

/** The variable of an image: `ged` the field, `cells.ged` the cells', `mri` the imaging, ... */
function kindOf(image: VoxelImage): Kind {
  if (IMAGING.includes(image.name)) return 'imaging'
  if (FLOW.includes(image.name)) return 'flow'
  if (image.kind === 'field') return image.name.startsWith(CELLS) ? 'cells' : 'field'
  return 'property'
}

/** The key of an image's variable: `field:ged`, `cells:ged`, `imaging:mri`, `flow:pressure`. */
function keyOf(image: VoxelImage): string {
  // The flow: key denotes a steady property. Timed pressure and velocity stay
  // in the flow menu, with field keys for playback, probes and courses.
  const kind = image.kind === 'field' && FLOW.includes(image.name) ? 'field' : kindOf(image)
  return `${kind}:${kind === 'cells' ? image.name.slice(CELLS.length) : image.name}`
}

/**
 * The variables of a voxel store, as the FEM viewer groups its own: the fields, the cells', the
 * imaging, the perfusion's and the other properties, each in the store's order. A variable's id is
 * its image's name, as the URL names it (`cells.ged`).
 */
export function voxelLayers(meta: VoxelMeta): LayerOption[] {
  const order: Kind[] = ['field', 'cells', 'imaging', 'flow', 'property']
  const images = [...meta.fields, ...meta.properties]
  return order.flatMap((kind) =>
    images
      .filter((image) => kindOf(image) === kind)
      .map((image) => ({
        key: keyOf(image),
        kind,
        id: image.name,
        units: image.units ?? image.info?.units ?? '',
        ...(image.info ? { hint: image.info.long_name } : {}),
      })),
  )
}

/** Whether the store's record says its run ended (`run.ended_utc`): every time is written. */
function endedOf(meta: VoxelMeta): boolean {
  return typeof meta.provenance?.run?.ended_utc === 'string'
}

/** Whether `a` and `b` are the same output time, s (each as the study and the store write it). */
const sameTime = (a: number, b: number): boolean =>
  Math.abs(a - b) <= 1e-9 * Math.max(1, Math.abs(a))

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === 'object' && v !== null && !Array.isArray(v)
const isList = <T>(v: unknown, item: (x: unknown) => x is T): v is T[] =>
  Array.isArray(v) && v.every(item)
const isString = (x: unknown): x is string => typeof x === 'string'
const isNumber = (x: unknown): x is number => typeof x === 'number'

/**
 * Whether the study of the store's record writes image `name` at output time `seconds`
 * (`voxel.images`, docs/methods/voxel/store.md: an entry holding both; without entries every image
 * at every time); undefined where the record holds no study, or a schedule of another shape.
 */
function scheduleOf(meta: VoxelMeta): ((name: string, seconds: number) => boolean) | undefined {
  const settings: unknown = meta.provenance?.settings
  if (!isRecord(settings)) return undefined
  const voxel = settings.voxel ?? {}
  if (!isRecord(voxel)) return undefined
  const entries = voxel.images ?? []
  if (!Array.isArray(entries)) return undefined
  const schedule: { images?: string[]; times?: number[] }[] = []
  for (const entry of entries) {
    if (!isRecord(entry)) return undefined
    const { images, times } = entry
    if (images !== undefined && !isList(images, isString)) return undefined
    if (times !== undefined && !isList(times, isNumber)) return undefined
    schedule.push({ ...(images ? { images } : {}), ...(times ? { times } : {}) })
  }
  if (schedule.length === 0) return () => true
  return (name, seconds) =>
    schedule.some(
      (e) =>
        (e.images?.includes(name) ?? true) && (e.times?.some((s) => sameTime(s, seconds)) ?? true),
    )
}

/** Whether image `image` has a level written at time index `t`. */
const heldAt = (image: VoxelImage, t: number): boolean =>
  image.levels.some((l) => l.ranges[t] != null)

/**
 * The number of output times written: every time of a run whose record has ended; while it runs,
 * the leading times at which every image the study writes there (`voxel.images`) has a level, so
 * that an image the study writes at some times only holds back none; where the store has no record
 * of its study, the leading times at which any image has a level.
 */
function writtenOf(meta: VoxelMeta): number {
  const T = meta.times.length
  if (endedOf(meta) || meta.fields.length === 0) return T
  const scheduled = scheduleOf(meta)
  for (let t = 0; t < T; t++) {
    const seconds = meta.times[t] ?? 0
    const whole = scheduled
      ? meta.fields.every((f) => !scheduled(f.name, seconds) || heldAt(f, t))
      : meta.fields.some((f) => heldAt(f, t))
    if (!whole) return t
  }
  return T
}

/**
 * Whether the store is written whole: its record's run ended; a store without the record of its
 * run once every output time is written.
 */
function completeOf(meta: VoxelMeta): boolean {
  return (
    endedOf(meta) || (meta.provenance?.run === undefined && writtenOf(meta) === meta.times.length)
  )
}

/**
 * The time indices of the `written` first at which `image` is written: all of them for a
 * property (one value for every time).
 */
function timesOf(image: VoxelImage, written: number): number[] {
  const times = Array.from({ length: written }, (_, t) => t)
  return image.kind === 'property' ? times : times.filter((t) => heldAt(image, t))
}

/**
 * `L*` of `image`: its finest level written at every time of the `written` first at which it is
 * written (a property: the finest with a range); undefined where none is.
 */
function finestEverywhere(image: VoxelImage, written: number): number | undefined {
  if (image.kind === 'property') {
    const level = image.levels.findIndex((l) => l.ranges[0] != null)
    return level < 0 ? undefined : level
  }
  const times = timesOf(image, written)
  if (times.length === 0) return undefined
  const level = image.levels.findIndex((l) => times.every((t) => l.ranges[t] != null))
  return level < 0 ? undefined : level
}

/**
 * The level the time courses of `points` (um) read at, for the images `images` over the `written`
 * first times: the finest written at every time each image is written at, whose reads (those
 * times, one for a property, times the distinct bricks of the points at that level, summed over
 * the images) fit `reads`; else the coarsest written at every time. A point off the grid reads
 * nothing. Where no level is written at every time, the coarsest level (its values NaN where it
 * is not written).
 */
export function courseLevel(
  meta: VoxelMeta,
  images: string[],
  points: readonly (readonly [number, number, number])[],
  written: number,
  reads: number = COURSE_READS,
): number {
  const found = images.flatMap((name) => imageIn(meta, name) ?? [])
  if (found.length === 0) return 0
  const levels = Math.min(...found.map((image) => image.levels.length))
  let coarsest: number | undefined
  for (let level = 0; level < levels; level++) {
    let total = 0
    let everywhere = true
    for (const image of found) {
      const lv = image.levels[level]
      const times = image.kind === 'property' ? [0] : timesOf(image, written)
      if (!lv || !times.every((t) => lv.ranges[t] != null)) {
        everywhere = false
        break
      }
      const bricks = new Set(
        points.flatMap((um) => {
          const at = voxelAt(meta, lv, um)
          return at ? [at.brick.join()] : []
        }),
      )
      total += times.length * bricks.size
    }
    if (!everywhere) continue
    if (total <= reads) return level
    coarsest = level
  }
  return coarsest ?? Math.max(levels - 1, 0)
}

/** The time indices `0` to `count - 1`, those nearest `near` first (the earlier of two alike). */
function nearestFirst(count: number, near: number): number[] {
  return Array.from({ length: count }, (_, t) => t).sort(
    (a, b) => Math.abs(a - near) - Math.abs(b - near) || a - b,
  )
}

/**
 * Runs tasks at most `n` at once, those of the lowest rank first and the first asked for among
 * those of a rank; one whose signal aborts while it waits leaves the queue and rejects.
 */
function limiter(n: number) {
  let running = 0
  /** The tasks waiting, by rank and then in the order asked for. */
  const queue: { rank: number; start: () => void }[] = []
  const next = (): void => {
    while (running < n) {
      const task = queue.shift()
      if (!task) return
      task.start()
    }
  }
  return <T>(task: () => Promise<T>, signal?: AbortSignal, rank = 0): Promise<T> =>
    new Promise<T>((resolve, reject) => {
      const leave = (): void => {
        const at = queue.indexOf(waiting)
        if (at >= 0) queue.splice(at, 1)
        reject(signal?.reason as Error)
      }
      const waiting = {
        rank,
        start(): void {
          signal?.removeEventListener('abort', leave)
          running++
          task()
            .then(resolve, reject)
            .finally(() => {
              running--
              next()
            })
        },
      }
      if (signal?.aborted) {
        reject(signal.reason as Error)
        return
      }
      signal?.addEventListener('abort', leave, { once: true })
      // after every task of its rank or a lower one: the first of a higher rank, by bisection
      let lo = 0
      let hi = queue.length
      while (lo < hi) {
        const mid = (lo + hi) >> 1
        if ((queue[mid]?.rank ?? 0) <= rank) lo = mid + 1
        else hi = mid
      }
      queue.splice(lo, 0, waiting)
      next()
    })
}

/**
 * The dimension of the store of `meta`: 2 where its grid is one voxel thick along z (`flatAxis`,
 * the voxel viewer's one rule of a flat store: a 2D lobule's), shown as a 2D result of the finite
 * elements is; else 3. A store flat along x or y shows in 3D, where its volume and iso views draw
 * nothing and say why (`flatNote`).
 */
function dimensionOf(meta: VoxelMeta): 2 | 3 {
  return flatAxis(meta.grid) === 2 ? 2 : 3
}

/** The box of the grid, um; a 2D store's (`dimensionOf`) z from 0 to 0. */
function boxOf(meta: VoxelMeta): Box3 {
  const { minUm, voxelUm, dims } = meta.grid
  const max = minUm.map((m, a) => m + (dims[a] ?? 0) * voxelUm) as [number, number, number]
  if (dimensionOf(meta) === 2) return { min: [minUm[0], minUm[1], 0], max: [max[0], max[1], 0] }
  return { min: [...minUm], max }
}

/**
 * The study's name in words: from the record of the run, else the store's own name (the folder
 * holding a `result.zarr`).
 */
function titleOf(meta: VoxelMeta): string {
  const study = meta.provenance?.simulation?.study.name
  if (study) return fileTitle(study)
  if (meta.href === IN_MEMORY) return meta.href
  const parts = meta.href.split(/[?#]/)[0]?.split('/').filter(Boolean) ?? []
  const last = parts.pop() ?? meta.href
  return last === 'result.zarr' ? (parts.pop() ?? last) : last.replace(/\.zarr$/, '')
}

export interface VoxelSourceOptions extends Pick<OpenOptions, 'fetch' | 'root'> {
  /** Makes a decoding worker of the probe (default one of decode.worker.ts; a test's own). */
  workers?: () => PoolWorker
}

/** Opens the result/5 store at `location` as a source; rejects naming it where it is not one. */
export async function openVoxelSource(
  location: StoreLocation,
  options: VoxelSourceOptions = {},
): Promise<VoxelSource> {
  const store = await openVoxelStore(location, options)
  const { meta } = store
  const layers = voxelLayers(meta)
  const images = new Map(layers.map((l) => [l.key, l.id]))
  const properties = new Set(meta.properties.map((p) => p.name))
  const caps: SourceCaps = {
    edges: true,
    // no tag image of a store is read yet
    tags: false,
    flow: FLOW.every((name) => imageIn(meta, name)),
    vessels: meta.vessels,
    slide: false,
    levels: true,
  }
  const listeners = new Set<() => void>()
  let refreshing = Promise.resolve()
  /** The bricks the probe read, made with its first read. */
  let bricks: BrickCache | undefined
  /** `close()` was called: the probe and the courses read no more. */
  let closed = false
  /** The bricks of the probe and the courses, made with the first read. */
  const bricksOf = (): BrickCache =>
    (bricks ??= new BrickCache(store, location, options.workers ? { spawn: options.workers } : {}))
  /**
   * The times the courses of all panels read, a few at once: those nearest the time shown when
   * each course was asked for first, whichever course they are of.
   */
  const courseSlot = limiter(COURSE_IN_FLIGHT)

  const imageOf = (key: string): string => {
    const name = images.get(key)
    if (name === undefined) throw new Error(`the store at ${meta.href} has no variable ${key}`)
    return name
  }

  return {
    kind: 'voxel',
    location,
    href: meta.href,
    // the record of the run names the study: it may come with a later refresh
    get title() {
      return titleOf(store.meta)
    },
    dimension: dimensionOf(meta),
    box: boxOf(meta),
    times: Float64Array.from(meta.times),
    caps,
    store,
    get meta() {
      return store.meta
    },
    layers: () => layers,
    written: () => writtenOf(store.meta),
    complete: () => completeOf(store.meta),
    imageOf,
    extent(key, t) {
      const name = images.get(key)
      const image = [...store.meta.fields, ...store.meta.properties].find((i) => i.name === name)
      if (!image) return undefined
      const written = writtenOf(store.meta)
      const level = finestEverywhere(image, written)
      const ranges = level === undefined ? undefined : image.levels[level]?.ranges
      if (!ranges) return undefined
      if (image.kind === 'property') return ranges[0] ?? undefined
      if (t !== 'all') return t < written ? (ranges[t] ?? undefined) : undefined
      let lo = Infinity
      let hi = -Infinity
      for (const at of timesOf(image, written)) {
        const r = ranges[at]
        if (!r) continue
        lo = Math.min(lo, r[0])
        hi = Math.max(hi, r[1])
      }
      return lo <= hi ? [lo, hi] : undefined
    },
    vessels: () => store.vessels(),
    async valueAt(key, t, um, signal) {
      const image = imageOf(key)
      if (closed) return undefined
      return bricksOf().valueAt(image, t, um, signal)
    },
    async course(key, points, onTime, signal, options = {}) {
      signal?.throwIfAborted()
      const image = imageOf(key)
      const meta = store.meta
      const written = writtenOf(meta)
      const level = options.level ?? courseLevel(meta, [image], points, written, options.reads)
      if (closed) return { level }
      const cache = bricksOf()
      const property = meta.properties.some((p) => p.name === image)
      const asked = options.times && new Set(options.times)
      const near = options.near ?? 0
      const times = nearestFirst(written, near).filter((t) => asked?.has(t) ?? true)
      if (property) {
        // the same at every time: read once, as the time shown
        const values = await courseSlot(
          () => cache.valuesAt(image, level, 0, points, signal),
          signal,
        )
        for (const t of times) onTime(t, values)
        return { level }
      }
      await Promise.all(
        times.map(async (t) => {
          const values = await courseSlot(
            () => cache.valuesAt(image, level, t, points, signal),
            signal,
            Math.abs(t - near),
          )
          signal?.throwIfAborted()
          onTime(t, values)
        }),
      )
      return { level }
    },
    close() {
      closed = true
      bricks?.destroy()
      bricks = undefined
    },
    // the engine writes the totals once, at the end of its run: none are asked for before (each
    // request a 404 the browser logs). One read is shared by every caller: an abort leaves it
    // running for the others
    async totals(signal) {
      signal?.throwIfAborted()
      if (!completeOf(store.meta)) return { time: new Float64Array(), series: [] }
      const totals = await store.totals()
      signal?.throwIfAborted()
      // Avascular fields use the blood storage key even in pressure-driven channels.
      // Keep that key for selection and use the field's native phase for display.
      const extracellular = new Set(
        store.meta.fields
          .filter((f) => f.info?.long_name === `${f.name} in the extracellular fluid`)
          .map((f) => f.name),
      )
      // Older bath stores may have no field descriptions.
      if (!properties.has('pressure')) {
        for (const s of totals.series) {
          const field = /^([^.]+)\.inflow\.bath$/.exec(s.name)?.[1]
          if (field) extracellular.add(field)
        }
      }
      if (!extracellular.size) return totals
      return {
        ...totals,
        series: totals.series.map((s) => {
          const field = /^(?:region\.[^.]+\.)?([^.]+)\./.exec(s.name)?.[1]
          if (!field || !extracellular.has(field)) return s
          const amount = /\.(?:amount|mean)\.blood$/.test(s.name)
          return {
            ...s,
            ...(amount
              ? { label: totalLabel(s.name).replace('in the blood', 'in the extracellular fluid') }
              : {}),
            description: s.description
              .replaceAll("the tissue's blood", 'the extracellular fluid')
              .replaceAll(
                'the blood, the lumen and the cells',
                'the extracellular fluid and the cells',
              )
              .replaceAll('the blood and the lumen', 'the extracellular fluid')
              .replaceAll("the lumen of the blood's trees", 'the vessel lumen'),
          }
        }),
      }
    },
    // an abort rejects, as every read of a source does, never throws
    record: (signal) =>
      Promise.resolve().then(() => {
        signal?.throwIfAborted()
        const provenance = store.meta.provenance
        if (!provenance) return null
        return {
          kind: 'voxel' as const,
          provenance,
          inputUrl: (path: string) => store.inputUrl(path),
          input: (path: string) => store.input(path),
        }
      }),
    on(_event, fn) {
      listeners.add(fn)
      return () => {
        listeners.delete(fn)
      }
    },
    refresh() {
      // one refresh at a time: a second waits for the first and reads again, so that each growth
      // is told once
      const run = refreshing.then(async () => {
        if (await store.refresh()) for (const fn of [...listeners]) fn()
      })
      refreshing = run.catch(() => undefined)
      return run
    },
  }
}
