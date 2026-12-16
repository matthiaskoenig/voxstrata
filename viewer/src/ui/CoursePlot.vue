<!--
  A plot over the output times: lanes of their own values and units over the one time axis, a
  line per series in its colour (the categorical palette of theme.css by its number, `--_pin-<n>`)
  with its number at its end, as an SVG plot drawn at the size it is shown (no scaled text), with
  the time shown marked across the lanes. A line hovered highlights its number everywhere. Each
  point is the pointer's target, with its words; on a line whose points lie closer than
  TARGET_PX (a voxel store's course of hundreds of times) the point nearest the pointer is the one
  target, made as the pointer moves and as the plot changes under it: thousands of points made
  anew with each line's growth took the page's frames. The pointer on it highlights its line,
  until it leaves the target or the plot. The time courses of the pinned points (TimeCourse.vue)
  and the totals of the run (TotalsPlot.vue) draw with it. Without a point to draw, the note
  instead, in a box of the plot's size.
-->
<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch, watchEffect } from 'vue'
import { displayUnits, formatNumber, formatTicks, formatTime, type TimeUnit } from './format'
import { laneAxis, niceTicks, spreadLabels, tickStep } from './ticks'
import CoursePoints from './CoursePoints.vue'
import type { PlotLane } from './course-plot'

const props = defineProps<{
  lanes: PlotLane[]
  unit: TimeUnit
  /** The number of the line highlighted. */
  highlight: number | undefined
  /** The time index shown. */
  t: number
  /** The time shown, s. */
  time: number
  /** The written times' first and last, s: the time axis. */
  span: [number, number]
  /** The plot in words. */
  description: string
  /** What the box shows without a point to draw. */
  note: string
  /** Each lane's name above it, also of one lane (default: of several only). */
  named?: boolean | undefined
}>()

const emit = defineEmits<{
  /** Highlight line `n`; undefined: none. */
  highlight: [n: number | undefined]
}>()

/** The plot of one lane, px: 126 alone, less beside others, each under its name. */
const ALONE = 126
const LANE = 72
const NAME = 16
const GAP = 10
const TOP = 8
const BOTTOM = 22
/** Each lane under its name. */
const several = computed(() => props.named || props.lanes.length > 1)
const laneHeight = computed(() => (props.lanes.length > 1 ? LANE : ALONE))
/** The plot's height: its lanes, at least that of one for the note. */
const height = computed(() => {
  const n = Math.max(props.lanes.length, 1)
  const lane = (several.value ? NAME : 0) + laneHeight.value
  return TOP + n * lane + (n - 1) * GAP + BOTTOM
})

const box = ref<HTMLDivElement>()
const width = ref(0)
let observer: ResizeObserver | undefined
onMounted(() => {
  observer = new ResizeObserver(([entry]) => {
    if (entry) width.value = Math.floor(entry.contentRect.width)
  })
  if (box.value) observer.observe(box.value)
})
onBeforeUnmount(() => observer?.disconnect())

/**
 * The room right of the plot for the numbers of the lines, px, and their least distance: the
 * letters' 10 px over their cap height, apart by a few px, not stacked touching.
 */
const LABEL_ROOM = 16
const END_GAP = 12
/** The least distance of the points drawn on a line, px. */
const DENSE_PX = 6
/** The least distance of the points which are each a target of the pointer, px. */
const TARGET_PX = 3
/** How near the pointer a point of a crowded line is its target, px. */
const REACH_PX = 8
/** The font size of the tick labels, px, and the width of a digit in it (tabular figures). */
const TICK_FONT = 11
const DIGIT = 0.6 * TICK_FONT

const plot = computed(() => {
  const all = props.lanes
  // the lines whose points are there are drawn; a lane without any says that it loads
  const known = all.flatMap((s) => s.lines.flatMap((l) => l.points))
  if (known.length === 0 || width.value <= 0) return undefined
  const innerH = laneHeight.value
  const count = 4
  const lanes = all.map((s, k) => {
    const points = s.lines.flatMap((l) => l.points)
    const axis = laneAxis(
      points.map((p) => p.value),
      innerH,
      several.value,
      count,
    )
    const top =
      TOP + k * ((several.value ? NAME + innerH : innerH) + GAP) + (several.value ? NAME : 0)
    return { s, ...axis, labels: axis.ticks.map((t) => t.label), top, loading: points.length === 0 }
  })
  // a lane without any value (every time a gap) has no tick label
  const left =
    Math.ceil(Math.max(0, ...lanes.flatMap((l) => l.labels.map((label) => label.length))) * DIGIT) +
    10
  const seconds = props.unit.seconds
  // the axis of all written times, the lines along it as far as they are loaded
  const [tFirst, tLast] = props.span
  const [x0, x1] = tLast > tFirst ? [tFirst, tLast] : [tFirst - 1, tFirst + 1]
  // about one time tick per 70 px
  const xCount = Math.max(2, Math.floor((width.value - left - 12) / 70))
  const xValues = niceTicks(x0 / seconds, x1 / seconds, xCount)
  const xLabels = formatTicks(xValues, tickStep(x0 / seconds, x1 / seconds, xCount))
  // room for half the label of a tick at the axis's end, and for the numbers of the lines
  const right = Math.max(LABEL_ROOM, Math.ceil(((xLabels.at(-1)?.length ?? 0) * DIGIT) / 2) + 2)
  const innerW = Math.max(width.value - left - right, 10)
  const sx = (time: number) => left + ((time - x0) / (x1 - x0)) * innerW
  // 1 px lines on the pixel grid
  const crisp = (n: number) => Math.round(n) + 0.5
  const last = lanes.at(-1)
  const bottom = (last?.top ?? TOP) + innerH
  return {
    left,
    right: left + innerW,
    crispLeft: crisp(left),
    firstTop: lanes[0]?.top ?? TOP,
    bottom,
    xTicks: xValues.map((v, i) => ({ x: crisp(sx(v * seconds)), label: xLabels[i] ?? '' })),
    sx,
    lanes: lanes.map(({ s, y0, y1, ticks, top, loading }) => {
      const sy = (v: number) => top + (1 - (v - y0) / (y1 - y0)) * innerH
      // each line's number at its end, where the numbers fit apart
      const ends = s.lines.flatMap((line) => {
        const end = line.points.filter((p) => Number.isFinite(p.value)).at(-1)
        return end ? [{ n: line.n, y: sy(end.value) }] : []
      })
      const placed = spreadLabels(
        ends.map((e) => e.y),
        END_GAP,
        top,
        top + innerH,
      )
      const endOf = new Map(ends.map((e, i) => [e.n, placed?.[i]]))
      return {
        key: s.key,
        label: s.label,
        units: s.units,
        top,
        bottom: top + innerH,
        crispBottom: crisp(top + innerH),
        nameY: top - 5,
        loading,
        middle: top + innerH / 2,
        yTicks: ticks.map((tick) => ({ y: crisp(top + tick.y), label: tick.label })),
        lines: s.lines.map((line) => {
          const finite = line.points.filter((p) => Number.isFinite(p.value))
          const endY = endOf.get(line.n)
          // closer than TARGET_PX: the point nearest the pointer is the one target (`target`)
          const crowded = finite.length > 1 && innerW / (finite.length - 1) < TARGET_PX
          return {
            n: line.n,
            name: line.name,
            mark: line.mark,
            style: line.style,
            data: line.data,
            end: endY === undefined ? undefined : { x: left + innerW + 5, y: endY },
            // broken where a value is none (NaN: a voxel store's absent brick, or a time its
            // image is not written at)
            path: line.points
              .map((p, i) => {
                if (!Number.isFinite(p.value)) return ''
                const move = i > 0 && Number.isFinite(line.points[i - 1]?.value) ? 'L' : 'M'
                return `${move}${sx(p.time).toFixed(2)} ${sy(p.value).toFixed(2)}`
              })
              .filter(Boolean)
              .join(' '),
            // points closer than their size (a voxel store's totals at many times) would bead the
            // line over: there the line alone shows, its points the pointer's targets only
            dense: finite.length > 1 && innerW / (finite.length - 1) < DENSE_PX,
            crowded,
            // each point's words made once with the plot, not at each time shown
            circles: crowded
              ? []
              : finite.map((p) => ({
                  ...p,
                  cx: sx(p.time),
                  cy: sy(p.value),
                  title: pointTitle(line.name, s, p),
                })),
            // the places of a crowded line's points, by time
            places: crowded ? finite.map((p) => ({ ...p, cx: sx(p.time), cy: sy(p.value) })) : [],
          }
        }),
      }
    }),
  }
})

/** A point's words: its line, lane, time and value. */
function pointTitle(name: string, lane: PlotLane, p: { time: number; value: number }): string {
  const at = formatTime(p.time, props.unit)
  return `${name}, ${lane.label} at ${at}: ${formatNumber(p.value)} ${displayUnits(lane.units)}`
}

/** The target of the pointer on a crowded line: the point nearest it, with its words. */
const target = ref<{
  n: number
  style: Record<string, string>
  t: number
  value: number
  cx: number
  cy: number
  title: string
}>()
const svg = ref<SVGSVGElement>()
/** The pointer over the plot, in the page's px (`clientX`, `clientY`); undefined: away. */
let pointer: [number, number] | undefined
/** The pointer is on the target: its line is highlighted (its `mouseenter`). */
let onTarget = false

/**
 * The point of a crowded line nearest the pointer, within REACH_PX. Where the pointer is on the
 * plot from the svg's box, as every engine has it (`offsetX` on an svg's child differs).
 */
function nearest(): typeof target.value {
  const p = plot.value
  // no pointer, no target: a plot drawn anew without it reads no layout
  if (!p || !pointer) return undefined
  const box = svg.value?.getBoundingClientRect()
  if (!box) return undefined
  const [x, y] = [pointer[0] - box.left, pointer[1] - box.top]
  let best: typeof target.value
  let bestD = REACH_PX
  for (const lane of p.lanes) {
    if (y < lane.top - REACH_PX || y > lane.bottom + REACH_PX) continue
    const s = props.lanes.find((l) => l.key === lane.key)
    for (const line of lane.lines) {
      if (!line.crowded || !s) continue
      const places = line.places
      // the first point at or right of the pointer, by bisection along time; it or the one before
      let lo = 0
      let hi = places.length
      while (lo < hi) {
        const mid = (lo + hi) >> 1
        if ((places[mid]?.cx ?? 0) < x) lo = mid + 1
        else hi = mid
      }
      for (const q of [places[lo - 1], places[lo]]) {
        if (!q) continue
        const d = Math.hypot(q.cx - x, q.cy - y)
        if (d >= bestD) continue
        bestD = d
        best = {
          n: line.n,
          style: line.style,
          t: q.t,
          value: q.value,
          cx: q.cx,
          cy: q.cy,
          title: pointTitle(line.name, s, q),
        }
      }
    }
  }
  return best
}

/**
 * The target made anew for where the pointer is: as it moves, and as the plot changes under it
 * (a line growing rescales its lane). A target of another line, or none, ends the highlight of
 * the one the pointer was on: no `mouseleave` comes from a target made anew or gone.
 */
function aim(): void {
  const next = nearest()
  if (onTarget && next?.n !== target.value?.n) leaveTarget()
  target.value = next
}

/** The pointer is on the target: its line highlighted. */
function enterTarget(n: number): void {
  onTarget = true
  emit('highlight', n)
}

/** The pointer left the target, or the target went: the highlight ends. */
function leaveTarget(): void {
  if (!onTarget) return
  onTarget = false
  emit('highlight', undefined)
}

function onPointerMove(event: PointerEvent): void {
  pointer = [event.clientX, event.clientY]
  aim()
}

/** The pointer left the plot: no target, and no highlight of one. */
function onPointerLeave(): void {
  pointer = undefined
  aim()
  leaveTarget()
}
watch(plot, aim)

/**
 * The mark of the time shown across the lanes, px: apart from the plot, which a new time shown
 * leaves as it is (playback steps it at up to 10 a second).
 */
const now = computed(() => {
  const p = plot.value
  return p ? Math.round(p.sx(props.time)) + 0.5 : 0
})

/** Whether the plot is drawn: points to draw, and room for them (else the note). */
const drawn = defineModel<boolean>('drawn', { default: false })
watchEffect(() => {
  drawn.value = plot.value !== undefined
})

/** A line's point of the plot. */
interface Circle {
  t: number
  value: number
  cx: number
  cy: number
}
/**
 * The point of each line at the time shown, where it has one: looked up once per time shown, not
 * at each of the template's reads, each of which read the time shown through the props at every
 * point (playback steps it at up to 10 a second, and a voxel store's totals have many points).
 */
const current = computed(() => {
  const t = props.t
  const found = new Map<object, Circle | undefined>()
  for (const lane of plot.value?.lanes ?? []) {
    for (const line of lane.lines) {
      const point = (line.crowded ? line.places : line.circles).find((p) => p.t === t)
      found.set(line, point)
    }
  }
  return found
})
/** The point of `line` at the time shown, where it has one. */
const at = (line: object): Circle | undefined => current.value.get(line)

/** A line of number `n`, while another one is highlighted. */
const dimmed = (n: number) => props.highlight !== undefined && props.highlight !== n
</script>

<template>
  <div ref="box" class="plot-box" :style="{ height: `${String(height)}px` }">
    <svg
      v-if="plot"
      ref="svg"
      :width="width"
      :height="height"
      :viewBox="`0 0 ${String(width)} ${String(height)}`"
      role="img"
      :aria-label="description"
      @pointermove="onPointerMove"
      @pointerleave="onPointerLeave"
    >
      <line
        class="now"
        :data-t="String(t)"
        :x1="now"
        :x2="now"
        :y1="plot.firstTop"
        :y2="plot.bottom"
      />
      <g v-for="lane in plot.lanes" :key="lane.key" class="lane" :data-layer="lane.key">
        <text v-if="several" class="lane-name" :x="plot.left" :y="lane.nameY">
          {{ lane.label }}
          <tspan v-if="lane.units" class="lane-units">({{ displayUnits(lane.units) }})</tspan>
        </text>
        <g class="grid">
          <line
            v-for="(tick, i) in lane.yTicks"
            :key="`y${String(i)}`"
            :x1="plot.left"
            :x2="plot.right"
            :y1="tick.y"
            :y2="tick.y"
          />
        </g>
        <g class="axis">
          <line :x1="plot.crispLeft" :x2="plot.crispLeft" :y1="lane.top" :y2="lane.bottom" />
          <line :x1="plot.left" :x2="plot.right" :y1="lane.crispBottom" :y2="lane.crispBottom" />
          <text
            v-for="(tick, i) in lane.yTicks.filter((tick) => tick.label)"
            :key="`yl${String(i)}`"
            :x="plot.left - 6"
            :y="tick.y"
            text-anchor="end"
            dominant-baseline="middle"
          >
            {{ tick.label }}
          </text>
        </g>
        <text
          v-if="lane.loading"
          class="lane-loading"
          :x="(plot.left + plot.right) / 2"
          :y="lane.middle"
          text-anchor="middle"
          dominant-baseline="middle"
        >
          Loading…
        </text>
        <g
          v-for="line in lane.lines"
          :key="line.n"
          class="line"
          :class="{ highlighted: line.n === highlight, dimmed: dimmed(line.n) }"
          v-bind="line.data"
          :style="line.style"
          @mouseenter="emit('highlight', line.n)"
          @mouseleave="emit('highlight', undefined)"
        >
          <path class="curve-hit" :d="line.path" />
          <path class="curve" :d="line.path" />
          <text
            v-if="line.end"
            class="end-label"
            :x="line.end.x"
            :y="line.end.y"
            dominant-baseline="central"
            aria-hidden="true"
          >
            {{ line.mark }}
          </text>
          <CoursePoints :points="line.circles" :dense="line.dense" />
          <!-- the point of the time shown, over the line's own -->
          <circle
            v-if="at(line)"
            class="current"
            :cx="at(line)?.cx"
            :cy="at(line)?.cy"
            r="3.5"
            :data-t="String(at(line)?.t)"
            :data-value="String(at(line)?.value)"
          />
        </g>
      </g>
      <!-- the target of the pointer on a crowded line -->
      <circle
        v-if="target"
        :key="target.n"
        class="point target"
        :style="target.style"
        :cx="target.cx"
        :cy="target.cy"
        r="3"
        :data-t="String(target.t)"
        :data-value="String(target.value)"
        @mouseenter="enterTarget(target.n)"
        @mouseleave="leaveTarget"
      >
        <title>{{ target.title }}</title>
      </circle>
      <g class="axis">
        <text
          v-for="(tick, i) in plot.xTicks"
          :key="`xl${String(i)}`"
          :x="tick.x"
          :y="plot.bottom + 15"
          text-anchor="middle"
        >
          {{ tick.label }}
        </text>
      </g>
    </svg>
    <p v-else class="plot-note">{{ note }}</p>
  </div>
</template>

<style scoped>
.plot-box {
  position: relative;
  overflow: hidden;
  min-width: 0;
}

svg {
  display: block;
  overflow: visible;
}

.grid line {
  stroke: var(--_line);
  stroke-width: var(--_axis-width);
  shape-rendering: crispEdges;
}

.axis line {
  stroke: var(--_fg-soft);
  stroke-width: var(--_axis-width);
  shape-rendering: crispEdges;
}

.axis text {
  fill: var(--_fg-soft);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}

.lane-name {
  fill: var(--_fg);
  font-size: 11px;
  font-weight: 600;
}

.lane-loading {
  fill: var(--_fg-soft);
  font-size: 11px;
}

.lane-units {
  fill: var(--_fg-soft);
  font-weight: 400;
}

.now {
  stroke: var(--_fg-soft);
  stroke-width: 1;
  stroke-dasharray: 3 3;
  shape-rendering: crispEdges;
}

.curve {
  fill: none;
  stroke: var(--pin);
  stroke-width: var(--_curve-width);
  stroke-linejoin: round;
}

/* the line's target for the pointer: wider than the line */
.curve-hit {
  fill: none;
  stroke: transparent;
  stroke-width: 10;
  pointer-events: stroke;
}

/* the point of the time shown: the pointer reaches the line's own point under it */
.current {
  fill: var(--_bg);
  stroke: var(--pin);
  stroke-width: 2;
  pointer-events: none;
}

.line {
  transition: opacity 0.12s;
}

.line.highlighted .curve {
  stroke-width: calc(var(--_curve-width) + 1px);
}

.line.dimmed {
  opacity: 0.25;
}

/* the point of a crowded line nearest the pointer */
.target {
  fill: var(--pin);
  stroke: var(--_bg);
  stroke-width: 1;
}

/* the number of a line at its end: in the ink of the text, beside the line's colour */
.end-label {
  fill: var(--_fg-soft);
  font-size: 10px;
  font-weight: 700;
  font-variant-numeric: tabular-nums;
}

.line.highlighted .end-label {
  fill: var(--_fg);
}

.plot-note {
  display: flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  height: 100%;
  margin: 0;
  padding: 0 16px;
  border: 1px dashed var(--_line);
  border-radius: 6px;
  color: var(--_fg-soft);
  text-align: center;
}
</style>
