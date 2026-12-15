// A parameter of the view in the page's URL which the shell keeps (the perfusion's `plines`,
// `arrows` and `aop`, flow-view.ts; the vessel trees' `trees`, `vop` and `wtrees`, vessels.ts):
// how it is read (`parse`: a value the view does not take is shown as the default, with a note,
// as those of view3d.ts) and written (`format`), and its state in a viewer (`useViewParam`). A
// parameter of a value per panel (`flines`, `vstyle`, `vcolour`: `tubes;;lines` for three panels,
// in their order) likewise (`usePerPanel`).
import { computed, ref, watch, type Ref, type WritableComputedRef } from 'vue'
import type { Parsed } from './view3d'

/** How a parameter of the URL is read and written. */
export interface ViewParam<T> {
  parse(text: string | undefined): Parsed<T>
  format(value: T): string
}

/**
 * A switch: `1` on; absent, empty or `0` off; another value off, said (`what` names it, plural:
 * `The pressure lines`). Off is written `0`, so that a page whose viewer has it on (the examples
 * of the docs) keeps it off on a reload once the user switched it off.
 */
export function switchParam(what: string): ViewParam<boolean> {
  return {
    parse(text) {
      if (text === '1') return { value: true, note: '' }
      if (!text || text === '0') return { value: false, note: '' }
      return { value: false, note: `${what} ${text} are neither 1 nor 0: they are off.` }
    },
    format: (on) => (on ? '1' : '0'),
  }
}

/**
 * An opacity: a share from 0 to 1; absent or empty 1, another value 1, said (`what` names it:
 * `The arrows' opacity`). Written to 0.01 (the sliders' steps without the rounding of their sums),
 * left out at 1.
 */
export function opacityParam(what: string): ViewParam<number> {
  return {
    parse(text) {
      if (!text) return { value: 1, note: '' }
      const value = Number(text)
      if (text.trim() !== '' && value >= 0 && value <= 1) return { value, note: '' }
      return { value: 1, note: `${what} ${text} is not a share from 0 to 1: they are opaque.` }
    },
    format(opacity) {
      const rounded = Math.round(opacity * 100) / 100
      return rounded === 1 ? '' : String(rounded)
    },
  }
}

/**
 * The state of `param` in a viewer, from the host's value (`given`, as the URL holds it): shown,
 * and reported back (`report`) only when the view takes it otherwise, which `note` says. The
 * user's choice (setting the returned value) is reported as the URL holds it and clears the note;
 * the host's later values are shown, not reported back, nor is its echo of what was reported.
 */
export function useViewParam<T>(
  param: ViewParam<T>,
  given: () => string | undefined,
  report: (text: string) => void,
  note: (note: string) => void,
): WritableComputedRef<T> {
  const first = given()
  const parsed = param.parse(first)
  const state = ref(parsed.value) as Ref<T>
  note(parsed.note)
  /** Tells the address what is shown, where the host gave something else. */
  const tell = (text: string | undefined) => {
    const shown = param.format(state.value)
    if (text !== undefined && text !== shown) report(shown)
  }
  tell(first)
  watch(given, (text) => {
    if ((text ?? '') === param.format(state.value)) return
    const next = param.parse(text)
    state.value = next.value
    note(next.note)
    tell(text)
  })
  return computed({
    get: () => state.value,
    set: (next) => {
      state.value = next
      note('')
      report(param.format(next))
    },
  })
}

/**
 * The values of `n` panels of `text` (`;` between them, in panel order; `tubes;;lines` for
 * three): each one of `values`, else undefined (empty, missing, or not one of them).
 */
export function parsePerPanel(
  text: string | undefined,
  n: number,
  values: readonly string[],
): (string | undefined)[] {
  const parts = (text ?? '').split(';')
  return Array.from({ length: n }, (_, k) => {
    const part = parts[k]?.trim() ?? ''
    return values.includes(part) ? part : undefined
  })
}

/** A parameter of a value per panel: its values, the one where none is given, its name. */
export interface PanelParam<T extends string> {
  values: readonly T[]
  /** The value of a panel the URL gives none of (written empty). */
  fallback: T
  /** What a value the view does not take is said of (`The flow lines`). */
  what: string
}

/** The per-panel values of `param` as the URL holds them: the fallback empty, the last kept. */
export function formatPerPanel<T extends string>(
  param: PanelParam<T>,
  shown: readonly T[],
): string {
  const parts = shown.map((v) => (v === param.fallback ? '' : v))
  while (parts.length > 0 && parts.at(-1) === '') parts.pop()
  return parts.join(';')
}

/**
 * What `text` of `n` panels gives that the view does not take: a value none of `param.values`,
 * values of more panels than there are; '' where it takes all.
 */
export function perPanelNote<T extends string>(
  param: PanelParam<T>,
  text: string | undefined,
  n: number,
): string {
  if (!text) return ''
  const parts = text.split(';')
  const notes = parts
    .slice(0, n)
    .map((part) => part.trim())
    .filter((part) => part !== '' && !(param.values as readonly string[]).includes(part))
    .map(
      (part) =>
        `${param.what} ${part} is none of ${param.values.join(', ')}: ` +
        `${param.fallback === '' ? 'off' : param.fallback} is shown.`,
    )
  if (parts.length > n && parts.slice(n).some((part) => part.trim() !== '')) {
    notes.push(
      `${param.what} are of ${String(parts.length)} panels, not ${String(n)}: ` +
        'the others are left out.',
    )
  }
  return notes.join(' ')
}

/** The values of a parameter per panel in a viewer (`usePerPanel`). */
export interface PerPanel<T extends string> {
  /** The value of the panel of `key` (the fallback where it has none). */
  of(key: string): T
  /** The user's choice for the panel of `key`: shown, and reported as the URL holds it. */
  set(key: string, value: T): void
}

/**
 * The values of `param` per panel in a viewer (by the panels' keys, `keys()` in their order),
 * from the host's `given()` (as the URL holds it): shown, and reported back (`report`) only where
 * the view takes it otherwise, which `note` says (until the user chooses again), also of the
 * host's later values. The user's choices are reported as the URL holds them, and so are the
 * values of the panels left when one goes or the order changes.
 */
export function usePerPanel<T extends string>(
  param: PanelParam<T>,
  given: () => string | undefined,
  keys: () => readonly string[],
  report: (text: string) => void,
  note: (note: string) => void,
): PerPanel<T> {
  const values: Ref<Record<string, T>> = ref({})
  const text = () =>
    formatPerPanel(
      param,
      keys().map((key) => values.value[key] ?? param.fallback),
    )
  /** The URL as last told or given. */
  let told = given() ?? ''
  function from(next: string | undefined): void {
    const k = keys()
    const parsed = parsePerPanel(next, k.length, param.values)
    values.value = Object.fromEntries(
      k.map((key, j) => [key, (parsed[j] as T | undefined) ?? param.fallback]),
    )
    note(perPanelNote(param, next, k.length))
  }
  /** Tells the address what is shown where it holds something else. */
  function tell(): void {
    const shown = text()
    if (shown === told) return
    told = shown
    report(shown)
  }
  from(given())
  if (given() !== undefined) tell()
  watch(given, (next) => {
    if ((next ?? '') === text()) return
    told = next ?? ''
    from(next)
    tell()
  })
  // a panel gone, added or moved: the URL in the panels' order again
  watch(
    () => keys().join('\n'),
    () => {
      tell()
    },
  )
  return {
    of: (key) => values.value[key] ?? param.fallback,
    set(key, value) {
      values.value = { ...values.value, [key]: value }
      note('')
      tell()
    },
  }
}
