// The refresh of a store which is still written: the button and the updates share one, and what
// went wrong shows until a refresh succeeds.
import { ref, type Ref } from 'vue'
import { errorSentence } from './notices'

/** One refresh of a store at a time, and the sentence of what failed. */
export interface SharedRefresh {
  /** Looking for new times failed: what is shown, cleared by the next refresh which succeeds. */
  readonly error: Ref<string>
  /** The refresh: one at a time; one which fails rejects with what went wrong. */
  readonly refresh: () => Promise<void>
  /** The button's refresh: what goes wrong shows in `error`. */
  readonly clicked: () => void
  /** Shows what went wrong in `error`. */
  readonly fail: (e: unknown) => void
}

/** The shared refresh of `read`, a store's own. */
export function sharedRefresh(read: () => Promise<void>): SharedRefresh {
  const error = ref('')
  let running: Promise<void> | undefined
  const fail = (e: unknown): void => {
    error.value = errorSentence(e)
  }
  const refresh = (): Promise<void> => {
    running ??= read()
      .then(() => {
        error.value = ''
      })
      .finally(() => {
        running = undefined
      })
    return running
  }
  return {
    error,
    refresh,
    clicked: () => {
      refresh().catch(fail)
    },
    fail,
  }
}
