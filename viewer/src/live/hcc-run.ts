// The HCC runs of the page: the worker (hcc.worker.ts) writes each run's result/5 store, whose
// files it posts; the page holds them in a `MemoryStore`, which a voxel source reads from the first
// output time on, again at most four times a second. A run's end is written into its store here:
// the worker of a stopped run is gone.
import { reactive, shallowRef } from 'vue'
import { MemoryStore, putChunks } from '../source/memory-store'
import { openVoxelSource } from '../source/voxel'
import type { VoxelSource } from '../source/types'
import {
  previewRun,
  type HccInputs,
  type HccDiagnostics,
  type HccMessage,
  type HccRequest,
  type HccRuntime,
  type HccSettings,
} from './hcc'
import { publishHcc } from './hcc-store'
import { settleIsolation } from './isolation'
import HccWorker from './hcc.worker?worker'

interface Runner {
  onmessage: ((event: MessageEvent<HccMessage>) => void) | null
  onerror: ((event: ErrorEvent) => void) | null
  postMessage(request: HccRequest): void
  terminate(): void
}

export function useHccRun(base: URL, spawn?: () => Runner) {
  const createWorker = spawn ?? (() => new HccWorker())
  type Phase = 'ready' | 'loading' | 'setup' | 'running' | 'complete' | 'stopped' | 'failed'
  const initial = {
    written: 0,
    eventCount: 0,
    counts: [] as number[],
    balance: null as HccDiagnostics['balance'] | null,
    total: 0,
    time: 0,
    seconds: 0,
    bytes: 0,
    initial: 0,
    current: 0,
    running: false,
    complete: false,
    error: '',
    phase: 'ready' as Phase,
    startedAt: '',
    endedAt: '',
    runtime: null as HccRuntime | null,
    inputs: null as HccInputs | null,
    configured: null as HccSettings | null,
  }
  const state = reactive({
    ...initial,
    settling: !spawn,
    isolated: globalThis.crossOriginIsolated,
    maxCores: Math.max(1, navigator.hardwareConcurrency || 1),
  })
  const source = shallowRef<VoxelSource>()
  /** The store of the run, once its inputs came. */
  let output: MemoryStore | undefined
  let worker: Runner | undefined
  let ticker: ReturnType<typeof setInterval> | undefined
  let startTime = 0
  let disposed = false
  if (!spawn) {
    const skip = new URLSearchParams(location.search).get('coi') === '0'
    void settleIsolation(new URL('coi.js', base), skip).then((isolated) => {
      if (disposed) return
      state.isolated = isolated
      state.settling = false
    })
  }

  function stop() {
    if (!worker) return
    state.seconds = (performance.now() - startTime) / 1000
    clearInterval(ticker)
    worker.terminate()
    worker = undefined
    state.running = false
    state.endedAt = new Date().toISOString()
    state.phase = state.error ? 'failed' : state.complete ? 'complete' : 'stopped'
    if (output && state.inputs) {
      const elapsed = state.complete ? state.seconds : undefined
      publishHcc(output, state.inputs.resources, elapsed, state.runtime, state.phase)
    }
    const last = source.value
    void last?.refresh().catch((error: unknown) => {
      if (source.value === last) state.error = String(error)
    })
  }

  function clearSource() {
    stop()
    source.value?.close()
    source.value = undefined
    output = undefined
  }

  function dispose() {
    disposed = true
    clearSource()
  }

  function run(settings: HccSettings) {
    if (disposed || state.settling) return
    clearSource()
    Object.assign(state, initial)
    state.configured = structuredClone(settings)
    try {
      previewRun(settings)
    } catch (error) {
      state.error = String(error)
      state.phase = 'failed'
      return
    }
    const started = new Date()
    state.startedAt = started.toISOString()
    startTime = performance.now()
    let current: Runner
    try {
      current = createWorker()
    } catch (error) {
      state.error = String(error)
      state.phase = 'failed'
      return
    }
    worker = current
    state.running = true
    state.phase = 'loading'
    ticker = setInterval(() => {
      state.seconds = (performance.now() - startTime) / 1000
    }, 200)
    let times: number[] = []
    let updated = -Infinity
    function fail(message: string) {
      if (worker !== current) return
      state.error = message
      stop()
    }
    current.onerror = (event) => {
      fail(event.message || 'The simulation worker failed to load.')
    }
    current.onmessage = ({ data }) => {
      if (worker !== current) return
      try {
        if ('runtime' in data) state.runtime = data.runtime
        switch (data.type) {
          case 'phase':
            state.phase = data.phase
            break
          case 'error':
            fail(data.message)
            break
          case 'inputs':
            state.inputs = data.inputs
            output = new MemoryStore()
            times = data.inputs.study.time.outputs
            state.total = times.length
            break
          case 'chunks':
            if (!output) throw new Error('Voxel output before the inputs.')
            putChunks(output, data)
            // the bytes of the images' and the lineage's chunks
            for (const [key, bytes] of data.files)
              if (key.includes('/c/')) state.bytes += bytes.byteLength
            break
          case 'frame':
            if (!output || data.index !== state.written)
              throw new Error('Out-of-order voxel output.')
            if (data.diagnostics) {
              state.counts = data.diagnostics.counts
              state.eventCount += data.diagnostics.events.length
              state.balance = data.diagnostics.balance
            }
            state.time = times[data.index] ?? 0
            if (data.index === 0) state.initial = data.volume
            state.current = data.volume
            state.written++
            break
          case 'written': {
            if (!output || data.written === 0 || data.state !== 'running') break
            // Re-read ranges at most four times a second, plus the final frame on stop.
            if (performance.now() - updated < 250) break
            updated = performance.now()
            if (data.written === 1) {
              const store = output
              void openVoxelSource(store)
                .then((next) => {
                  if (output === store) {
                    source.value = next
                    if (!state.running) return next.refresh()
                  } else next.close()
                })
                .catch((error: unknown) => {
                  if (output === store) {
                    state.error = String(error)
                    stop()
                  }
                })
            } else
              void source.value?.refresh().catch((error: unknown) => {
                fail(String(error))
              })
            break
          }
          case 'done':
            if (!state.total || state.total !== state.written)
              throw new Error('Missing voxel output times.')
            state.complete = true
            stop()
            break
        }
      } catch (error) {
        fail(String(error))
      }
    }
    current.postMessage({ base: base.href, settings })
  }
  return { state, source, run, stop, dispose, files: () => output }
}
