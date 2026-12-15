// A call at most every `ms`: the first at once, the last of those within an interval at its end;
// and a group of such calls run together.
// What the range over all times uses to widen as frames arrive, a few times a second.

export interface Throttled {
  (): void
  /** A pending call now. */
  flush(): void
  /** A pending call dropped. */
  cancel(): void
}

export function throttle(fn: () => void, ms: number): Throttled {
  let last = -Infinity
  let timer: ReturnType<typeof setTimeout> | undefined
  const run = () => {
    timer = undefined
    last = Date.now()
    fn()
  }
  const throttled = () => {
    if (timer !== undefined) return
    const wait = last + ms - Date.now()
    if (wait <= 0) run()
    else timer = setTimeout(run, wait)
  }
  throttled.flush = () => {
    if (timer === undefined) return
    clearTimeout(timer)
    run()
  }
  throttled.cancel = () => {
    clearTimeout(timer)
    timer = undefined
  }
  return throttled
}

/**
 * A group of throttled calls (the time courses of a store's panels): each member's calls, as
 * `throttle`'s, at most every `ms`, but all the members called within an interval run together,
 * in one task, in the order first called: what they change is drawn once, not once a member. The
 * first call runs at the next task.
 */
export function throttleGroup(ms: number): (fn: () => void) => Throttled {
  let last = -Infinity
  let timer: ReturnType<typeof setTimeout> | undefined
  const pending = new Set<() => void>()
  const run = () => {
    timer = undefined
    last = Date.now()
    const due = [...pending]
    pending.clear()
    for (const fn of due) fn()
  }
  return (fn) => {
    const throttled = () => {
      pending.add(fn)
      timer ??= setTimeout(run, Math.max(0, last + ms - Date.now()))
    }
    throttled.flush = () => {
      if (!pending.delete(fn)) return
      fn()
    }
    throttled.cancel = () => {
      pending.delete(fn)
    }
    return throttled
  }
}
