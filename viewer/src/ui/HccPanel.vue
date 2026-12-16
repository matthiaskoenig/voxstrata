<script setup lang="ts">
import { computed, reactive, ref, toRaw, watch } from 'vue'
import {
  previewRun,
  defaults,
  categories,
  eventMinutes,
  defaultCpuThreads,
  directions,
  DAY,
  resourceOptions,
  gridSizes,
  minimumWasmMiB,
} from '../live/hcc'
import type { useHccRun } from '../live/hcc-run'
import { archive } from '../live/hcc-store'

const props = defineProps<{ run: ReturnType<typeof useHccRun> }>()
const state = props.run.state
const settings = reactive(structuredClone(defaults))
const exclusive = computed(() => settings.model === 'exclusive')
const saving = ref(false)
const saveError = ref('')
const submitted = ref('')
watch(
  () => settings.model,
  (model) => {
    if (model === 'continuous' && settings.grid > 30) settings.grid = 30
  },
)
watch(
  () => settings.grid,
  (grid) => {
    settings.resources.wasmMiB = Math.max(settings.resources.wasmMiB, minimumWasmMiB(grid))
    if (grid > 40) settings.resources.resultMiB = Math.max(settings.resources.resultMiB, 1024)
  },
)
watch(
  () => state.settling,
  (settling) => {
    if (!settling) settings.resources.cores = defaultCpuThreads(state.maxCores, state.isolated)
  },
  { immediate: true },
)
const preview = computed(() => {
  try {
    if (settings.resources.cores > state.maxCores)
      throw new Error(
        `The browser reports ${String(state.maxCores)} logical CPUs. Choose at most that many threads.`,
      )
    return { bytes: previewRun(settings).bytes, error: '' }
  } catch (error) {
    return { bytes: 0, error: String(error) }
  }
})
const labels = {
  ready: 'Ready',
  loading: 'Loading modules',
  setup: 'Preparing SBML model',
  running: 'Simulating',
  complete: 'Complete',
  stopped: 'Stopped',
  failed: 'Failed',
}
const status = computed(() =>
  state.error ? 'Failed' : state.settling ? 'Preparing browser' : labels[state.phase],
)
const timings = computed(() => {
  const t = state.runtime
  return t
    ? ([
        ['Load modules', t.loadMs],
        ['Prepare model', t.setupMs],
        ['Numerical simulation', t.simulationMs],
        ['Capture results', t.captureMs],
      ] as const)
    : []
})
const mib = (bytes: number) => (bytes / 1024 ** 2).toFixed(1)
const outputRate = computed(() => {
  const rate = state.written / (state.seconds || 1)
  return rate.toFixed(rate > 0 && rate < 1 ? 3 : 1)
})
const localTime = (iso: string) => new Date(iso).toLocaleString()
const changed = computed(() => state.written > 0 && submitted.value !== JSON.stringify(settings))
function start() {
  submitted.value = JSON.stringify(settings)
  saveError.value = ''
  props.run.run(toRaw(settings))
}
async function download() {
  const files = props.run.files()
  if (!files) return
  saving.value = true
  saveError.value = ''
  try {
    const url = URL.createObjectURL(await archive(files))
    const link = document.createElement('a')
    link.href = url
    link.download = 'hcc-result.zip'
    link.click()
    setTimeout(() => {
      URL.revokeObjectURL(url)
    }, 60000)
  } catch (error) {
    saveError.value = String(error)
  } finally {
    saving.value = false
  }
}
</script>
<template>
  <form
    id="hcc"
    :data-model="settings.model"
    :data-events="state.eventCount"
    :data-written="state.written"
    :data-complete="state.complete"
    :data-running="state.running"
    :data-seconds="state.seconds"
    :data-bytes="state.bytes"
    :data-error="state.error"
    :data-initial-mm3="state.initial"
    :data-current-mm3="state.current"
    :data-cores="state.runtime?.cores ?? 0"
    :data-memory="state.runtime?.memoryBytes ?? 0"
    :data-pooled="state.runtime?.poolStats?.pooled ?? 0"
    @submit.prevent="start"
  >
    <fieldset :disabled="state.running || saving || state.settling">
      <legend>Simulation</legend>
      <label
        >Model<select id="model" v-model="settings.model" class="input">
          <option value="exclusive">Exclusive</option>
          <option value="continuous">Continuous</option>
        </select></label
      >
      <p v-if="exclusive">
        Each voxel holds one tissue state. Division, resistance, death and clearance occur as
        discrete events.
      </p>
      <p v-else>Each voxel can contain a continuous mixture of tumor and liver tissue.</p>
      <label
        >Grid
        <select id="grid" v-model="settings.grid" class="input">
          <option v-for="n in gridSizes" :key="n" :value="n" :disabled="!exclusive && n > 30">
            {{ n }}³ · {{ 3000 / n }} µm
          </option>
        </select>
      </label>
      <p>3 mm cube · {{ (settings.grid ** 3).toLocaleString() }} voxels</p>
      <label
        >Duration (days)<input
          id="days"
          v-model.number="settings.days"
          class="input"
          type="number"
          min="1"
          max="168"
          required
      /></label>
      <label
        >Transport<select id="flow" v-model="settings.flow" class="input">
          <option value="convection">Convection</option>
          <option value="diffusion">{{ exclusive ? 'No imposed flow' : 'Diffusion only' }}</option>
        </select></label
      >
      <p v-if="exclusive && settings.flow === 'diffusion'">
        Both faces have equal pressure. Local changes in fluid volume can still drive flow.
      </p>
      <label v-if="settings.flow === 'convection'"
        >ΔP (Pa)<input
          id="pressure"
          v-model.number="settings.pressure"
          class="input"
          type="number"
          min="0"
          step="any"
          required
      /></label>
      <label class="dose-label" for="dose">
        Lenvatinib inlet <output for="dose">{{ settings.dose }} nM</output>
      </label>
      <input
        id="dose"
        v-model.number="settings.dose"
        type="range"
        min="0"
        max="40"
        step="0.1"
        :aria-valuetext="String(settings.dose) + ' nM'"
      />
      <div class="dose-scale" aria-hidden="true"><span>0 nM</span><span>40 nM</span></div>
      <p>Lenvatinib enters at x = 0. The opposite face is held at 0 nM.</p>
      <label
        >CPU threads
        <input
          id="cores"
          v-model.number="settings.resources.cores"
          class="input"
          type="number"
          min="1"
          :max="state.isolated ? state.maxCores : 1"
          step="1"
          :disabled="!state.isolated"
          required
        />
      </label>
      <p id="cpu-available">{{ state.maxCores }} logical CPUs available.</p>
      <p v-if="!state.settling && !state.isolated">
        Parallel workers are unavailable in this page. Simulation uses one CPU thread.
      </p>
    </fieldset>
    <details id="resources">
      <summary>Memory limits</summary>
      <fieldset :disabled="state.running || saving || state.settling">
        <label
          >WASM limit
          <select id="wasm-memory" v-model.number="settings.resources.wasmMiB" class="input">
            <option v-for="n in resourceOptions.wasmMiB" :key="n" :value="n">{{ n }} MiB</option>
          </select>
        </label>
        <label
          >Results budget
          <select id="result-memory" v-model.number="settings.resources.resultMiB" class="input">
            <option v-for="n in resourceOptions.resultMiB" :key="n" :value="n">{{ n }} MiB</option>
          </select>
        </label>
        <label
          >GPU atlas budget
          <select id="gpu-memory" v-model.number="settings.resources.gpuMiB" class="input">
            <option v-for="n in resourceOptions.gpuMiB" :key="n" :value="n">{{ n }} MiB</option>
          </select>
        </label>
        <p v-if="!preview.error">Estimated result arrays: {{ mib(preview.bytes) }} MiB.</p>
        <p v-else role="alert">{{ preview.error }}</p>

        <p>
          Separate budgets for the main simulator, saved arrays and rendering. Event logs, browser,
          compiler and extra worker memory are additional. GPU rendering does not accelerate the
          numerical simulation.
        </p>
      </fieldset>
    </details>
    <fieldset :disabled="state.running || saving || state.settling">
      <legend>Initial tumor</legend>
      <template v-if="exclusive">
        <label class="stack"
          >Initialization
          <select id="initialization" v-model="settings.initialization" class="input">
            <option value="burden">Preserve burden</option>
            <option value="dense">Dense extent</option>
          </select>
        </label>
        <p>
          {{
            settings.initialization === 'burden'
              ? 'A smaller centered ellipsoid preserves the original tumor volume up to voxel rounding. Resistant cells form its central core.'
              : 'Every site in the ellipsoid starts as tumor, roughly five times the original tumor volume. Resistant cells form its central core.'
          }}
        </p>
        <label
          >Random seed<input
            id="seed"
            v-model.number="settings.seed"
            class="input"
            type="number"
            min="0"
            max="4294967295"
            required
        /></label>
        <label
          >Event interval
          <select id="event-minutes" v-model="settings.eventMinutes" class="input">
            <option v-for="minutes in eventMinutes" :key="minutes" :value="minutes">
              {{ minutes }} min
            </option>
          </select>
        </label>
      </template>
      <div class="axes">
        <span v-for="axis in directions" :key="axis" class="label">{{ axis }}</span>
        <span class="wide">Semiaxes (µm)</span>
        <input
          v-for="(axis, i) in directions"
          :id="'radius-' + axis"
          :key="'r' + axis"
          v-model.number="settings.axes[i]"
          class="input"
          :aria-label="axis + ' semiaxis (µm)'"
          type="number"
          min="1"
          max="1500"
          step="any"
          required
        />
        <span class="wide">Rotation (°)</span>
        <input
          v-for="(axis, i) in directions"
          :id="'angle-' + axis"
          :key="'a' + axis"
          v-model.number="settings.rotation[i]"
          class="input"
          :aria-label="axis + ' rotation (degrees)'"
          type="number"
          min="-360"
          max="360"
          step="any"
          required
        />
      </div>
      <p>Centered ellipsoid, rotated in x, y, z order. Equal axes give a sphere.</p>
    </fieldset>
    <p v-if="preview.error" class="input-error" role="alert">{{ preview.error }}</p>
    <div class="actions">
      <button
        id="run"
        class="button primary"
        :disabled="state.running || saving || state.settling || !!preview.error"
      >
        Run
      </button>
      <button id="stop" type="button" class="button" :disabled="!state.running" @click="run.stop">
        Stop
      </button>
    </div>
    <section>
      <strong role="status">{{ status }}</strong>
      <p v-if="changed">Inputs changed. Run again to update the result.</p>
      <template v-if="state.total">
        <progress :max="state.total" :value="state.written" aria-label="Simulation progress" />
        <p>
          {{ state.written }} / {{ state.total }} frames · day
          {{ Number((state.time / DAY).toFixed(3)) }}
        </p>
        <p>
          {{ state.seconds.toFixed(2) }} s ·
          {{ (state.time / DAY / (state.seconds || 1)).toFixed(2) }} days/s ·
          {{ (state.bytes / 1024 ** 2).toFixed(1) }} MiB
        </p>
        <p v-if="state.written && state.initial">
          Viable tumor (mm³)<br />{{ state.initial.toPrecision(4) }} →
          {{ state.current.toPrecision(4) }} ({{
            ((state.current / state.initial - 1) * 100).toFixed(2)
          }}%)
        </p>
        <p v-else-if="state.written" role="alert">
          No voxel center lies inside the seed. Increase the semiaxes or grid resolution.
        </p>
      </template>
      <dl v-if="state.counts.length" id="patch-counts">
        <template v-for="(category, i) in categories" :key="i">
          <dt>{{ category.label }}</dt>
          <dd>{{ state.counts[i]?.toLocaleString() }} voxels</dd>
        </template>
        <dt>Events</dt>
        <dd>{{ state.eventCount.toLocaleString() }}</dd>
      </dl>
      <details v-if="state.startedAt" id="run-info" open>
        <summary>Run information</summary>
        <dl>
          <dt>Started</dt>
          <dd>
            <time :datetime="state.startedAt">{{ localTime(state.startedAt) }}</time>
          </dd>
          <template v-if="state.endedAt"
            ><dt>Ended</dt>
            <dd>
              <time :datetime="state.endedAt">{{ localTime(state.endedAt) }}</time>
            </dd></template
          >
          <dt>Wall time</dt>
          <dd>{{ state.seconds.toFixed(3) }} s</dd>
          <dt>Frames</dt>
          <dd>{{ state.written }} / {{ state.total }}</dd>
          <dt>Output rate</dt>
          <dd>{{ outputRate }} frames/s</dd>
          <dt>Result arrays</dt>
          <dd>{{ mib(state.bytes) }} MiB / {{ state.configured?.resources.resultMiB }} MiB</dd>
          <template v-if="state.configured">
            <dt>Model</dt>
            <dd>{{ state.configured.model }}</dd>
            <template v-if="state.configured.model === 'exclusive'">
              <dt>Random seed</dt>
              <dd>{{ state.configured.seed }}</dd>
              <dt>Event interval</dt>
              <dd>{{ state.configured.eventMinutes }} min</dd>
              <dt>Initialization</dt>
              <dd>
                {{
                  state.configured.initialization === 'dense' ? 'Dense extent' : 'Preserve burden'
                }}
              </dd>
              <template v-if="state.balance">
                <dt>Fluid residual</dt>
                <dd>{{ state.balance.fluidResidual.toExponential(3) }} µm³</dd>
                <dt>Drug residual</dt>
                <dd>{{ state.balance.soluteResidual.toExponential(3) }} mM µm³</dd>
              </template>
            </template>
            <dt>Grid</dt>
            <dd>{{ state.configured.grid }}³ · 3 mm cube</dd>
            <dt>Requested CPU</dt>
            <dd>
              {{ state.configured.resources.cores }} thread{{
                state.configured.resources.cores === 1 ? '' : 's'
              }}
            </dd>
            <dt>GPU atlas budget</dt>
            <dd>{{ state.configured.resources.gpuMiB }} MiB</dd>
          </template>
          <template v-if="state.runtime">
            <dt>Allocated CPU</dt>
            <dd id="active-cores">
              {{ state.runtime.cores }} thread{{ state.runtime.cores === 1 ? '' : 's' }}
            </dd>
            <dt>WASM memory</dt>
            <dd>
              {{ mib(state.runtime.memoryBytes) }} MiB /
              {{ state.configured?.resources.wasmMiB }} MiB
            </dd>
            <dt>SBML groups</dt>
            <dd>{{ state.runtime.groupedCells }} distinct cells</dd>
            <template v-for="[label, ms] in timings" :key="label"
              ><dt>{{ label }}</dt>
              <dd>{{ (ms / 1000).toFixed(3) }} s</dd></template
            >
            <template v-if="state.runtime.poolStats"
              ><dt>Pooled calls</dt>
              <dd>
                {{ state.runtime.poolStats.pooled }} pooled ·
                {{ state.runtime.poolStats.local }} local
              </dd></template
            >
          </template>
          <template v-if="state.inputs"
            ><dt>Engine</dt>
            <dd>
              {{ state.inputs.engine.version }} ·
              {{ state.inputs.engine.commit?.slice(0, 8) ?? 'unknown commit' }}
            </dd></template
          >
        </dl>
        <p v-if="state.runtime?.fallback" role="status">{{ state.runtime.fallback }}</p>
        <p>Phase timings exclude final GPU rendering and ZIP creation.</p>
      </details>
      <p v-if="state.error || saveError" role="alert">{{ state.error || saveError }}</p>
      <button
        v-if="state.complete"
        id="download"
        type="button"
        class="button"
        :disabled="saving"
        @click="download"
      >
        {{ saving ? 'Preparing ZIP…' : 'Result + inputs (.zip)' }}
      </button>
      <p>
        Cell fractions refer to the whole voxel. This illustrative model is uncalibrated for HCC.
      </p>
    </section>
  </form>
</template>
<style scoped>
details {
  min-width: 0;
}
summary {
  cursor: pointer;
  font-weight: 600;
}
details[open] > summary {
  margin-bottom: 12px;
}
dl {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.2fr);
  gap: 6px 10px;
  margin: 12px 0;
}
dt {
  color: var(--muted);
}
dd {
  margin: 0;
  overflow-wrap: anywhere;
}
form {
  display: grid;
  gap: 14px;
  padding: 16px;
  font-variant-numeric: tabular-nums;
}
fieldset,
section {
  display: grid;
  gap: 8px;
  min-width: 0;
  margin: 0;
  padding: 0;
  border: 0;
}
legend,
strong {
  padding: 0;
  font-weight: 600;
}
legend {
  margin-bottom: 8px;
}
label,
.actions,
.axes {
  display: grid;
  gap: 6px;
  align-items: center;
  grid-template-columns: repeat(2, minmax(0, 1fr));
}
.stack {
  grid-template-columns: minmax(0, 1fr);
}
.dose-label output {
  text-align: right;
}
.dose-scale {
  display: flex;
  justify-content: space-between;
  color: var(--muted);
  font-size: var(--_font-size-small);
}
#dose {
  width: 100%;
  margin: 0;
}
.axes {
  grid-template-columns: repeat(3, minmax(0, 1fr));
}
.axes .label {
  text-align: center;
}
.wide {
  grid-column: 1/-1;
}
.input,
progress {
  width: 100%;
  min-width: 0;
  accent-color: var(--_accent);
}
progress {
  height: 8px;
}
@container voxstrata-viewer (min-width:1100px) {
  .actions {
    position: sticky;
    bottom: 0;
    background: var(--_bg);
    padding-block: 8px;
    z-index: 1;
  }
}
.button[aria-pressed='true'] {
  color: var(--_accent);
  border-color: var(--_accent);
}
.primary {
  background: var(--_accent);
  border-color: var(--_accent);
  color: var(--_bg);
  font-weight: 600;
}
p {
  margin: 0;
  color: var(--_fg-soft);
  font-size: var(--_font-size-small);
  line-height: 1.4;
  overflow-wrap: anywhere;
}
#resources[open] ~ .input-error {
  display: none;
}
[role='alert'] {
  color: var(--_error);
}
@container voxstrata-viewer (min-width:600px) and (max-width:1099px) {
  form {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    align-items: start;
    gap: 16px 28px;
  }
}
</style>
