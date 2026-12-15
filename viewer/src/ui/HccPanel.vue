<script setup lang="ts">
import { computed, reactive, ref, toRaw } from 'vue'
import { defaults, directions, DAY } from '../live/hcc'
import type { useHccRun } from '../live/hcc-run'
import { archive } from '../live/hcc-store'

const props = defineProps<{ run: ReturnType<typeof useHccRun> }>()
const state = props.run.state
const settings = reactive(structuredClone(defaults))
const saving = ref(false)
const saveError = ref('')
const submitted = ref('')
const status = computed(() => {
  if (state.error) return 'Failed'
  if (state.complete) return 'Complete'
  if (state.running) return state.written ? 'Running' : 'Starting'
  return submitted.value ? 'Stopped' : 'Ready'
})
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
    :data-written="state.written"
    :data-complete="state.complete"
    :data-running="state.running"
    :data-seconds="state.seconds"
    :data-bytes="state.bytes"
    :data-error="state.error"
    :data-initial-mm3="state.initial"
    :data-current-mm3="state.current"
    @submit.prevent="start"
  >
    <fieldset :disabled="state.running || saving">
      <legend>Simulation</legend>
      <label
        >Grid
        <select id="grid" v-model="settings.grid" class="input">
          <option v-for="n in [10, 20, 30]" :key="n" :value="n">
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
          <option value="diffusion">Diffusion only</option>
        </select></label
      >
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
      <label
        >Inlet (nM)<input
          id="dose"
          v-model.number="settings.dose"
          class="input"
          type="number"
          min="0"
          step="any"
          required
      /></label>
      <div class="presets">
        <button
          v-for="dose in [0, 0.4, 4, 40]"
          :key="dose"
          type="button"
          class="button small"
          :aria-pressed="dose === settings.dose"
          @click="settings.dose = dose"
        >
          {{ dose }}
        </button>
      </div>
      <p>Lenvatinib enters at x = 0. The opposite face is held at 0 nM.</p>
    </fieldset>
    <fieldset :disabled="state.running || saving">
      <legend>Initial tumor</legend>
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
    <div class="actions">
      <button id="run" class="button primary" :disabled="state.running || saving">Run</button>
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
.presets,
.axes {
  display: grid;
  gap: 6px;
  align-items: center;
  grid-template-columns: repeat(2, minmax(0, 1fr));
}
.presets {
  grid-template-columns: repeat(4, minmax(0, 1fr));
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
