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
  /** The values taken, the fallback among them (written as itself: `0`, `tubes`). */
  values: readonly T[]
  /** The value of a panel the URL gives none of (an empty entry). */
  fallback: T
  /** The fallback in words where a note says it is shown (`off`); none: the value itself. */
  fallbackName?: string
  /** What a value the view does not take is said of (`A panel's flow lines`). */
  what: string
}

/**
 * The per-panel values `shown` as the URL holds them: each panel's, the fallback too (`0;1`), so
 * that a value chosen back to the fallback stays so over a page's own attribute, as the switches'
 * `0` does.
 */
export function formatPerPanel(shown: readonly string[]): string {
  return shown.join(';')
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
        `${param.fallbackName ?? param.fallback} is shown.`,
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

/** A panel's value, by the key of its variable now. */
interface Slot<T> {
  key: string
  value: T
}

/**
 * The slots of the panels `next` (keys in their order) after `before`'s: a panel kept or moved
 * keeps its value; a panel whose variable was switched in place (another key at the same place,
 * as many panels, the old key gone) keeps its slot's; a new panel has `fallback`. A variable which
 * left forgets its value: added again it is a new panel.
 */
export function reslot<T>(
  before: readonly Slot<T>[],
  next: readonly string[],
  fallback: T,
): Slot<T>[] {
  const of = new Map(before.map((s) => [s.key, s.value]))
  const switched = before.length === next.length
  return next.map((key, k) => {
    const kept = of.get(key)
    if (kept !== undefined) return { key, value: kept }
    const old = before[k]
    const replaced = switched && old !== undefined && !next.includes(old.key)
    return { key, value: replaced ? old.value : fallback }
  })
}

/**
 * The values of `param` per panel in a viewer (the panels' slots, `keys()` the keys of their
 * variables in their order; `reslot`), from the host's `given()` (as the URL holds it): shown,
 * and reported back (`report`) only where the view takes it otherwise, which `note` says (until
 * the user chooses again), also of the host's later values. Once the host gave values or the user
 * chose one, the URL holds every panel's (`formatPerPanel`), told again when a panel goes, comes
 * or moves; before, nothing.
 */
export function usePerPanel<T extends string>(
  param: PanelParam<T>,
  given: () => string | undefined,
  keys: () => readonly string[],
  report: (text: string) => void,
  note: (note: string) => void,
): PerPanel<T> {
  /** The panels' slots, as of the keys `of` last saw; `version` counts their changes. */
  let slots: Slot<T>[] = []
  let seen = ''
  const version = ref(0)
  /** The slots of the panels now: moved along when the panels changed since. */
  function now(): Slot<T>[] {
    const k = keys()
    const joined = k.join('\n')
    if (joined !== seen) {
      slots = reslot(slots, k, param.fallback)
      seen = joined
    }
    return slots
  }
  /** Whether the URL holds the panels' values: the host gave some, or the user chose one. */
  let held = !!given()
  const text = () => (held ? formatPerPanel(now().map((s) => s.value)) : '')
  /** The URL as last told or given. */
  let told = given() ?? ''
  /** The values of `next`; whether the view takes them otherwise (and says so). */
  function from(next: string | undefined): boolean {
    const k = keys()
    const parsed = parsePerPanel(next, k.length, param.values)
    slots = k.map((key, j) => ({ key, value: (parsed[j] as T | undefined) ?? param.fallback }))
    seen = k.join('\n')
    held = !!next
    version.value++
    const said = perPanelNote(param, next, k.length)
    note(said)
    return said !== ''
  }
  /** Tells the address what is shown where it holds something else. */
  function tell(): void {
    const shown = text()
    if (shown === told) return
    told = shown
    report(shown)
  }
  if (from(given())) tell()
  watch(given, (next) => {
    if ((next ?? '') === told) return
    told = next ?? ''
    if (from(next)) tell()
  })
  // a panel gone, added or moved: the URL in the panels' order again
  watch(
    () => keys().join('\n'),
    () => {
      now()
      version.value++
      tell()
    },
  )
  return {
    of(key) {
      // a dependency of whoever reads it (a render): the slots change with `version`
      if (version.value < 0) return param.fallback
      return now().find((s) => s.key === key)?.value ?? param.fallback
    },
    set(key, value) {
      slots = now().map((s) => (s.key === key ? { key, value } : s))
      held = true
      version.value++
      note('')
      tell()
    },
  }
}
