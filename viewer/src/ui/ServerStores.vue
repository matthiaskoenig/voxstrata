<!--
  The stores and runs of a server (`voxstrata serve`, docs/serve.md), as the page `?store=<server
  root>` shows them: each store with its kind and the output times written, a link that opens it in
  the viewer, and the server's runs with their state, a run going stopped by its button. Where the
  server starts runs, "New run" opens a dialog of the request (`RunRequest`: the study and the
  output directory, relative to the served directory, and optionally the engine, the voxel edge
  with the voxel engine, and the threads); Enter starts the run and Escape closes the dialog, and
  what the server refuses shows under the form. The list follows `/api/events` (server.ts
  `watchServer`), so stores and runs change as the server says.
-->
<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId } from 'vue'
import type { serve1 } from '@voxstrata/contract'
import type { RequestFetch } from '../source/index-fetch'
import {
  ServerError,
  startRun,
  stopRun,
  storeUrl,
  watchServer,
  type ServerView,
} from '../source/server'
import { TokenRefused } from '../source/token'

type RunRecord = serve1.RunRecord
type RunRequest = serve1.RunRequest
type StoreEntry = serve1.StoreEntry

const props = defineProps<{
  /** The server's root URL (`http://127.0.0.1:8787/`). */
  base: string
}>()

const emit = defineEmits<{
  /** The server wants a token, or refused the one held: its origin. */
  token: [origin: string]
  /** The server answered: its stores are listed. */
  ready: []
  /** The address is no server's (or refused the viewer): nothing is listed. */
  failed: []
}>()

const plain: RequestFetch = (request) => fetch(request)
/** The server's root as shown: without a trailing slash. */
const shown = computed(() => props.base.replace(/\/+$/, ''))

const view = ref<ServerView>({ stores: [], runs: [], state: 'connecting' })
/** What keeps the list from the server now (it tries again), empty once it answers. */
const reach = ref('')
/** Whether the address is no server's: the list is not tried again. */
const gaveUp = ref(false)
let told = false
const watcher = watchServer(props.base, plain, {
  onChange: (next) => {
    view.value = next
    if (next.state === 'live') {
      reach.value = ''
      if (!told) {
        told = true
        emit('ready')
      }
    }
  },
  onError: (e, final) => {
    if (e instanceof TokenRefused) {
      emit('token', e.origin)
      return
    }
    reach.value = e instanceof Error ? e.message : String(e)
    gaveUp.value = final
    if (final) emit('failed')
  },
})
onBeforeUnmount(() => {
  watcher.close()
})

const runsOn = computed(() => view.value.info?.runs === true)

/** The kind of a store, by its format. */
function kindOf(entry: StoreEntry): string {
  if (entry.format === 'result/4') return 'finite elements'
  if (entry.format === 'result/5') return 'voxels'
  return entry.format
}

/** The newest run of the server that writes the store at `path`. */
function runOf(path: string): RunRecord | undefined {
  return view.value.runs.find((r) => r.store === path || r.out === path)
}

/** A store's state in words: one which failed because its run was stopped says so. */
function stateOf(entry: StoreEntry): string {
  if (entry.state !== 'failed') return entry.state
  return runOf(entry.path)?.state === 'stopped' ? 'stopped' : 'failed'
}

/** The page that opens the store in the viewer: this page with `?result=` for `?store=`. */
function pageOf(entry: StoreEntry): string {
  const page = new URL(location.href)
  page.searchParams.delete('store')
  page.searchParams.set('result', storeUrl(props.base, entry))
  page.hash = ''
  return page.href
}

/** The page of the store of a run, once it is listed. */
function runPage(run: RunRecord): string | undefined {
  const entry = view.value.stores.find((s) => s.path === run.store)
  return entry ? pageOf(entry) : undefined
}

const clock = new Intl.DateTimeFormat(undefined, {
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
})
const day = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' })
/** When a run reached its last state, in local time (with the day where it is not today). */
function whenOf(run: RunRecord): string {
  const at = new Date(run.states.at(-1)?.at ?? '')
  if (Number.isNaN(at.getTime())) return ''
  const today = new Date().toDateString() === at.toDateString()
  return today ? clock.format(at) : `${day.format(at)}, ${clock.format(at)}`
}

/** What a run's state says, in words. */
function runText(run: RunRecord): string {
  if (run.state === 'starting') return 'starting'
  if (run.state === 'running') return 'running'
  if (run.state === 'done') return 'done'
  if (run.state === 'stopped') return 'stopped'
  return run.exit !== undefined && run.exit !== null
    ? `failed (exit ${String(run.exit)})`
    : 'failed'
}

const going = (run: RunRecord): boolean => run.state === 'starting' || run.state === 'running'

/** The runs being stopped, by id, and what a stop met. */
const stopping = ref(new Set<string>())
const stopError = ref('')
async function stop(run: RunRecord): Promise<void> {
  stopError.value = ''
  stopping.value = new Set([...stopping.value, run.id])
  try {
    await stopRun(props.base, run.id, plain)
  } catch (e) {
    if (e instanceof TokenRefused) emit('token', e.origin)
    else stopError.value = `Run ${run.id} was not stopped: ${messageOf(e)}`
  } finally {
    const left = new Set(stopping.value)
    left.delete(run.id)
    stopping.value = left
  }
}

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e)
}

// the dialog of a new run
const dialog = ref<HTMLDialogElement>()
const opener = ref<HTMLButtonElement>()
const studyField = ref<HTMLInputElement>()
const id = useId()
const study = ref('')
const out = ref('')
const engine = ref<'' | 'fem' | 'voxel'>('')
// a field of type number gives a number where its text is one (v-model), else its text
const voxelUm = ref<string | number>('')
const threads = ref<string | number>('')
const starting = ref(false)
const startError = ref('')

function openDialog(): void {
  startError.value = ''
  dialog.value?.showModal()
  // the study of the last run is kept, selected: typing replaces it
  void nextTick(() => {
    studyField.value?.focus()
    studyField.value?.select()
  })
}

function closeDialog(): void {
  dialog.value?.close()
}

// while a request is under way the fields are read-only, not disabled: the one in focus keeps it

/** Escape while a run is being started: the dialog stays until the server answers. */
function onCancel(event: Event): void {
  if (starting.value) event.preventDefault()
}

/** The dialog closed (its button, Escape or a run started): the focus goes back to its opener. */
function onClosed(): void {
  startError.value = ''
  opener.value?.focus()
}

/** The request of the form, or what is missing from it. */
function requestOf(): RunRequest | string {
  const request: RunRequest = {
    type: 'run_request',
    study: study.value.trim(),
    out: out.value.trim(),
  }
  if (!request.study || !request.out) return 'Give the study and the output directory.'
  if (engine.value) request.engine = engine.value
  if (engine.value === 'voxel' && String(voxelUm.value).trim()) {
    const um = Number(voxelUm.value)
    if (!(um > 0)) return 'The voxel edge is a number above 0.'
    request.voxel_um = um
  }
  if (String(threads.value).trim()) {
    const n = Number(threads.value)
    if (!Number.isInteger(n) || n < 1) return 'The threads are a whole number from 1.'
    request.threads = n
  }
  return request
}

/** What the server's refusal of a run says, by its status. */
function refusal(e: unknown): string {
  if (!(e instanceof ServerError)) return `The server could not be reached: ${messageOf(e)}`
  const text = e.message.charAt(0).toUpperCase() + e.message.slice(1)
  const sentence = /[.!?]$/.test(text) ? text : `${text}.`
  if (e.status === 409) return `${sentence} Stop a run, or wait until one ends.`
  return sentence
}

async function start(): Promise<void> {
  if (starting.value) return
  const request = requestOf()
  if (typeof request === 'string') {
    startError.value = request
    return
  }
  startError.value = ''
  starting.value = true
  try {
    await startRun(props.base, request, plain)
    out.value = ''
    closeDialog()
  } catch (e) {
    if (e instanceof TokenRefused) {
      closeDialog()
      emit('token', e.origin)
    } else {
      startError.value = refusal(e)
    }
  } finally {
    starting.value = false
  }
}
</script>

<template>
  <section class="server" :data-server-state="view.state" aria-label="Stores and runs">
    <p v-if="!gaveUp" id="server-title" class="soft">
      Stores of voxstrata serve at <span class="where">{{ shown }}</span>
      <span v-if="view.state === 'reconnecting'" class="live-note"> · reconnecting…</span>
    </p>
    <p v-if="reach && gaveUp" class="message" role="alert">
      No stores at {{ shown }}: it is no voxstrata serve, or it refused the viewer ({{ reach }}).
    </p>
    <p v-else-if="reach" class="message" role="alert">
      The server at {{ shown }} does not answer: {{ reach }}. Trying again.
    </p>

    <template v-if="!gaveUp">
      <div class="head">
        <h2 class="title">Stores</h2>
      </div>
      <p v-if="view.state === 'connecting' && !reach" class="soft">Listing…</p>
      <p v-else-if="view.stores.length === 0 && view.state !== 'connecting'" class="soft">
        No stores yet. A run writes one below the served directory.
      </p>
      <ul v-else-if="view.stores.length" class="list" aria-label="Stores">
        <li
          v-for="entry in view.stores"
          :key="entry.path"
          class="row store"
          :data-path="entry.path"
          :data-state="entry.state"
        >
          <a class="name" :href="pageOf(entry)">{{ entry.path }}</a>
          <span class="kind">{{ kindOf(entry) }}</span>
          <span class="progress" :title="`${entry.written} of ${entry.times} output times written`">
            <span class="bar" aria-hidden="true">
              <span
                class="fill"
                :style="{ width: `${entry.times ? (100 * entry.written) / entry.times : 0}%` }"
              />
            </span>
            <span class="count">{{ entry.written }} of {{ entry.times }}</span>
          </span>
          <span class="state" :class="stateOf(entry)">{{ stateOf(entry) }}</span>
        </li>
      </ul>

      <div class="head runs-head">
        <h2 class="title">Runs</h2>
        <button
          v-if="runsOn"
          ref="opener"
          type="button"
          class="button small"
          aria-haspopup="dialog"
          @click="openDialog"
        >
          New run
        </button>
      </div>
      <p v-if="view.info && !runsOn" class="soft">
        This server does not start runs (it was started with --max-runs 0).
      </p>
      <p v-else-if="view.info && view.runs.length === 0" class="soft">No runs yet.</p>
      <ul v-if="view.runs.length" class="list" aria-label="Runs">
        <li
          v-for="run in view.runs"
          :key="run.id"
          class="row run"
          :data-id="run.id"
          :data-state="run.state"
        >
          <span class="name">
            <a v-if="runPage(run)" :href="runPage(run)">{{ run.out }}</a>
            <template v-else>{{ run.out }}</template>
          </span>
          <span class="kind" :title="run.study">{{ run.study }}</span>
          <span class="when">{{ whenOf(run) }}</span>
          <span class="state" :class="run.state">{{ runText(run) }}</span>
          <button
            v-if="going(run)"
            type="button"
            class="button small stop"
            :disabled="stopping.has(run.id)"
            :aria-label="`Stop run ${run.out}`"
            @click="stop(run)"
          >
            Stop
          </button>
          <p v-if="run.state === 'failed' && run.log_tail.length" class="tail">
            {{ run.log_tail.at(-1) }}
          </p>
        </li>
      </ul>
      <p v-if="stopError" class="message" role="alert">{{ stopError }}</p>
    </template>

    <dialog
      ref="dialog"
      class="run-dialog"
      :aria-labelledby="`${id}-title`"
      @close="onClosed"
      @cancel="onCancel"
    >
      <form
        class="run-form"
        :aria-busy="starting ? 'true' : 'false'"
        novalidate
        @submit.prevent="start"
      >
        <div class="dialog-head">
          <h2 :id="`${id}-title`" class="title">New run</h2>
          <button
            type="button"
            class="close"
            aria-label="Close"
            :disabled="starting"
            @click="closeDialog"
          >
            ×
          </button>
        </div>
        <p class="soft hint">
          Paths are relative to the served directory. The output must not exist yet.
        </p>
        <div class="fields">
          <label class="label" :for="`${id}-study`">Study</label>
          <input
            :id="`${id}-study`"
            ref="studyField"
            v-model="study"
            class="input"
            type="text"
            name="study"
            placeholder="studies/lobule.study.json"
            autocomplete="off"
            spellcheck="false"
            :readonly="starting"
          />
          <label class="label" :for="`${id}-out`">Output</label>
          <input
            :id="`${id}-out`"
            v-model="out"
            class="input"
            type="text"
            name="out"
            placeholder="runs/lobule-1"
            autocomplete="off"
            spellcheck="false"
            :readonly="starting"
          />
          <label class="label" :for="`${id}-engine`">Engine</label>
          <select
            :id="`${id}-engine`"
            v-model="engine"
            class="input"
            name="engine"
            :disabled="starting"
          >
            <option value="">As in the study</option>
            <option value="fem">Finite elements (fem)</option>
            <option value="voxel">Voxels (voxel)</option>
          </select>
          <template v-if="engine === 'voxel'">
            <label class="label" :for="`${id}-voxel`">Voxel edge, µm</label>
            <input
              :id="`${id}-voxel`"
              v-model="voxelUm"
              class="input"
              type="number"
              name="voxel_um"
              min="0"
              step="any"
              placeholder="As in the study"
              :readonly="starting"
            />
          </template>
          <label class="label" :for="`${id}-threads`">Threads</label>
          <input
            :id="`${id}-threads`"
            v-model="threads"
            class="input"
            type="number"
            name="threads"
            min="1"
            step="1"
            placeholder="Default"
            :readonly="starting"
          />
        </div>
        <p v-if="startError" class="message" role="alert">{{ startError }}</p>
        <div class="actions">
          <button type="button" class="button" :disabled="starting" @click="closeDialog">
            Cancel
          </button>
          <button type="submit" class="button primary" :disabled="starting">Start</button>
        </div>
      </form>
    </dialog>
  </section>
</template>

<style scoped>
.server {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.server p {
  margin: 0;
}

.where {
  color: var(--_fg);
  overflow-wrap: anywhere;
}

.head {
  display: flex;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
  min-height: var(--_control-height);
  margin-top: 8px;
}

.title {
  margin: 0;
  color: var(--_fg-soft);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.list {
  margin: 0;
  padding: 0;
  overflow: hidden;
  list-style: none;
  border: 1px solid var(--_line);
  border-radius: 8px;
  background: var(--_bg-card);
}

/* a row: the name, its kind, how far it is and its state, in columns of the same widths */
.row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 12em) 9em 8.5em 3.8em;
  gap: 4px 14px;
  align-items: center;
  min-height: 36px;
  padding: 6px 12px;
  box-sizing: border-box;
}

.row + .row {
  border-top: 1px solid var(--_line);
}

.name {
  min-width: 0;
  overflow: hidden;
  font-weight: 500;
  text-overflow: ellipsis;
  white-space: nowrap;
}

a {
  color: var(--_accent);
  text-decoration: none;
  border-radius: 3px;
}

a:hover {
  text-decoration: underline;
}

a:focus-visible {
  outline: 2px solid var(--_accent);
  outline-offset: 2px;
}

.kind,
.when {
  min-width: 0;
  overflow: hidden;
  color: var(--_fg-soft);
  font-size: var(--_font-size-small);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.when {
  font-variant-numeric: tabular-nums;
}

.progress {
  display: flex;
  gap: 8px;
  align-items: center;
}

.bar {
  flex: 1 1 auto;
  height: 4px;
  overflow: hidden;
  border-radius: 2px;
  background: color-mix(in srgb, var(--_fg) 20%, transparent);
}

.fill {
  display: block;
  height: 100%;
  background: var(--_accent);
  transition: width 0.2s ease-out;
}

.count {
  flex: none;
  color: var(--_fg-soft);
  font-size: var(--_font-size-small);
  font-variant-numeric: tabular-nums;
}

.state {
  grid-column: 4;
  justify-self: start;
  padding: 1px 7px;
  border: 1px solid var(--_line);
  border-radius: 999px;
  color: var(--_fg-soft);
  font-size: var(--_font-size-small);
  line-height: 1.4;
  white-space: nowrap;
}

/* a run's button in a column of its own, so that the states line up in theirs */
.stop {
  grid-column: 5;
  justify-self: end;
}

.state.running,
.state.starting {
  border-color: color-mix(in srgb, var(--_accent) 55%, transparent);
  color: var(--_accent);
}

.state.failed,
.state.stopped {
  border-color: color-mix(in srgb, var(--_error) 55%, transparent);
  color: var(--_error);
}

.tail {
  grid-column: 1 / -1;
  overflow: hidden;
  color: var(--_fg-soft);
  font-family: var(--_font-mono);
  font-size: var(--_font-size-small);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.soft {
  color: var(--_fg-soft);
}

.live-note {
  color: var(--_fg-soft);
}

.message {
  color: var(--_error);
  overflow-wrap: anywhere;
}

/* the dialog of a new run, as the run record's (RunRecordDialog.vue) */
.run-dialog {
  width: min(460px, calc(100vw - 32px));
  padding: 0;
  color: var(--_fg);
  background: var(--_bg);
  border: 1px solid var(--_line);
  border-radius: var(--_radius);
  box-shadow: 0 12px 40px rgb(0 0 0 / 22%);
  font-family: var(--_font);
  font-size: var(--_font-size);
  line-height: 1.45;
}

.run-dialog::backdrop {
  background: rgb(16 24 40 / 40%);
}

.run-form {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 0 16px 16px;
}

.dialog-head {
  display: flex;
  gap: 10px;
  align-items: center;
  margin: 0 -16px;
  padding: 12px 16px;
  border-bottom: 1px solid var(--_line);
}

.dialog-head .title {
  color: var(--_fg);
  font-size: 15px;
  letter-spacing: normal;
  text-transform: none;
}

.close {
  box-sizing: border-box;
  flex: none;
  width: 26px;
  height: 26px;
  margin-left: auto;
  padding: 0;
  border: 1px solid var(--_line);
  border-radius: 6px;
  background: var(--_bg-card);
  color: var(--_fg);
  font-family: inherit;
  font-size: 16px;
  line-height: 1;
  cursor: pointer;
}

.close:hover:not(:disabled) {
  background: var(--_bg-soft);
}

.close:focus-visible {
  outline: 2px solid var(--_accent);
  outline-offset: 1px;
}

.hint {
  font-size: var(--_font-size-small);
}

/* the labels in a column of their own, the fields as wide as the rest */
.fields {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  gap: 8px 12px;
  align-items: center;
}

.fields .label {
  font-size: var(--_font-size);
}

.fields .input {
  width: 100%;
}

.fields .input::placeholder {
  color: color-mix(in srgb, var(--_fg-soft) 70%, transparent);
}

.actions {
  display: flex;
  gap: 8px;
  justify-content: flex-end;
}

.button.primary {
  border-color: var(--_accent);
  background: var(--_accent);
  color: var(--_bg);
  font-weight: 500;
}

.button.primary:hover:not(:disabled) {
  border-color: var(--_accent);
  filter: brightness(1.08);
}

@container voxstrata-viewer (max-width: 719px) {
  .row {
    grid-template-columns: minmax(0, 1fr) auto 3.8em;
  }

  .state {
    grid-column: 2;
  }

  .stop {
    grid-column: 3;
  }

  .row .kind,
  .row .when {
    display: none;
  }

  .row .progress {
    grid-column: 1 / -1;
    grid-row: 2;
  }
}
</style>
