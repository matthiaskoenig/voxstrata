import { reactive, shallowRef } from 'vue'
import { openVoxelSource } from '../source/voxel'
import type { VoxelSource } from '../source/types'
import type { HccMessage, HccRequest, HccSettings } from './hcc'
import { hccStore } from './hcc-store'
import HccWorker from './hcc.worker?worker'

interface Runner {
  onmessage: ((event: MessageEvent<HccMessage>) => void) | null
  onerror: ((event: ErrorEvent) => void) | null
  postMessage(request: HccRequest): void
  terminate(): void
}

export function useHccRun(base: URL, spawn: () => Runner = () => new HccWorker()) {
  const initial = {
    written: 0,
    total: 0,
    time: 0,
    seconds: 0,
    bytes: 0,
    initial: 0,
    current: 0,
    running: false,
    complete: false,
    error: '',
  }
  const state = reactive({ ...initial })
  const source = shallowRef<VoxelSource>()
  let output: ReturnType<typeof hccStore> | undefined
  let worker: Runner | undefined
  let ticker: ReturnType<typeof setInterval> | undefined
  let startTime = 0

  function stop() {
    if (!worker) return
    state.seconds = (performance.now() - startTime) / 1000
    clearInterval(ticker)
    worker.terminate()
    worker = undefined
    state.running = false
    output?.publish(state.complete ? state.seconds : undefined)
    const last = source.value
    void last?.refresh().catch((error: unknown) => {
      if (source.value === last) state.error = String(error)
    })
  }

  function dispose() {
    stop()
    source.value?.close()
    source.value = undefined
    output = undefined
  }

  function run(settings: HccSettings) {
    dispose()
    Object.assign(state, initial)
    const started = new Date()
    startTime = performance.now()
    let current: Runner
    try {
      current = spawn()
    } catch (error) {
      state.error = String(error)
      return
    }
    worker = current
    state.running = true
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
        switch (data.type) {
          case 'error':
            fail(data.message)
            break
          case 'inputs':
            output = hccStore(data.inputs, started)
            times = data.inputs.study.time.outputs
            state.total = times.length
            break
          case 'frame': {
            if (!output || data.index !== state.written)
              throw new Error('Out-of-order voxel output.')
            output.append(data.index, data.images)
            for (const image of Object.values(data.images)) state.bytes += image.byteLength
            state.time = times[data.index] ?? 0
            if (data.index === 0) state.initial = data.volume
            state.current = data.volume
            state.written++
            // Re-read ranges at most four times a second, plus the final frame on stop.
            if (performance.now() - updated < 250) break
            updated = performance.now()
            output.publish()
            if (data.index === 0) {
              const store = output
              void openVoxelSource(store.reader)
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
  return { state, source, run, stop, dispose, files: () => output?.files }
}
