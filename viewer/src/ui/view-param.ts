// A parameter of the view in the page's URL which the shell keeps, of two kinds.
//
// One of a single value for the whole viewer (the vessel trees' `trees`, `vop` and `wtrees`,
// vessels.ts; the arrows' opacity `aop`, flow-view.ts): how it is read (`parse`: a value the view
// does not take is shown as the default, with a note, as those of view3d.ts) and written
// (`format`), and its state in a viewer (`useViewParam`).
//
// One of a value per panel (`view`, `mode`, `edges`, `tags`, `plines`, `arrows`, `flines`,
// `vectors`, `vstyle`, `vcolour`): `usePerPanel`, whose grammar is one for all of them. A text
// without a `;` is every panel's value (`view=3d`); a text with one gives each panel its own, in
// the panels' order, an empty entry meaning the default (`view=3d;2d`, `vstyle=tubes;;lines`).
// The URL holds one value while the panels agree and the `;` form where they differ.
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
      return { value: false, note: switchNote(what, text) }
    },
    format: (on) => (on ? '1' : '0'),
  }
}

/** What a switch of a value which is neither 1 nor 0 says. */
export function switchNote(what: string, text: string): string {
  return `${what} ${text} are neither 1 nor 0: they are off.`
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

/** A parameter of a value per panel: how a panel's entry is read and written, and its default. */
export interface PanelParam<T> {
  /** What a note names it by, plural (`A panel's flow lines`). */
  what: string
  /** The value of a panel whose entry is empty or missing. */
  fallback: T
  /** The value of entry `text` (trimmed and not empty); undefined: none the view takes. */
  read(text: string): T | undefined
  /**
   * A panel's value as the URL holds it. A value chosen back to the default is written as
   * itself (`0`, `tubes`), so that it stays over a page's own attribute; only a value with no
   * word of its own (the tags a panel outlines by default) is written empty.
   */
  write(value: T): string
  /** What an entry the view does not take is said of. */
  noteOf(text: string): string
}

/** A per-panel parameter of a few named values (`tubes`, `lines`, `off`). */
export function enumParam<T extends string>(options: {
  /** The values taken, the fallback among them (written as itself: `0`, `tubes`). */
  values: readonly T[]
  /** The value of a panel the URL gives none of (an empty entry). */
  fallback: T
  /** The fallback in words where a note says it is shown (`off`); none: the value itself. */
  fallbackName?: string
  /** What a value the view does not take is said of (`A panel's flow lines`). */
  what: string
  /** What such a value is said of in full; none: of `what`, the values and the fallback. */
  noteOf?: (text: string) => string
}): PanelParam<T> {
  const { values, fallback, fallbackName, what } = options
  return {
    what,
    fallback,
    read: (text) => values.find((v) => v === text),
    write: (value) => value,
    noteOf:
      options.noteOf ??
      ((text) =>
        `${what} ${text} is none of ${values.join(', ')}: ${fallbackName ?? fallback} is shown.`),
  }
}

/**
 * A per-panel switch of `what` (`The pressure lines`): `1` on, `0` off, an empty entry `on` where
 * `on`, else off; another value the same, said. Off is written `0`, as a viewer's switch is.
 */
export function panelSwitch(what: string, on: boolean): PanelParam<'0' | '1'> {
  return enumParam<'0' | '1'>({
    values: ['1', '0'],
    fallback: on ? '1' : '0',
    fallbackName: on ? 'on' : 'off',
    what,
    noteOf: (text) => switchNote(what, text),
  })
}

/**
 * The values of `n` panels of `text`, each read by `read`: a text without a `;` is every panel's
 * (`3d`); one with a `;` is the panels' in their order (`3d;2d`, `tubes;;lines`). An entry which
 * is empty, missing or none the view takes is undefined (the panel's default).
 */
export function parsePerPanel<T>(
  text: string | undefined,
  n: number,
  read: (part: string) => T | undefined,
): (T | undefined)[] {
  const given = text ?? ''
  const of = (part: string | undefined) => {
    const entry = part?.trim() ?? ''
    return entry === '' ? undefined : read(entry)
  }
  // one value, for every panel
  if (!given.includes(';')) {
    const all = of(given)
    return Array.from({ length: n }, () => all)
  }
  const parts = given.split(';')
  return Array.from({ length: n }, (_, k) => of(parts[k]))
}

/**
 * The per-panel values `shown` (each written) as the URL holds them: one value while every panel
 * has it (`0`, so that a value chosen back to the default stays so over a page's own attribute,
 * as the switches' `0` does), else the panels' in their order (`0;1`).
 */
export function formatPerPanel(shown: readonly string[]): string {
  const first = shown[0]
  if (first !== undefined && shown.every((text) => text === first)) return first
  return shown.join(';')
}

/**
 * What `text` of `n` panels gives that the view does not take: an entry `param` does not read,
 * values of more panels than there are; '' where it takes all.
 */
export function perPanelNote<T>(param: PanelParam<T>, text: string | undefined, n: number): string {
  if (!text) return ''
  const parts = text.includes(';') ? text.split(';') : [text]
  const notes = parts
    .slice(0, text.includes(';') ? n : 1)
    .map((part) => part.trim())
    .filter((part) => part !== '' && param.read(part) === undefined)
    .map((part) => param.noteOf(part))
  if (parts.length > n && parts.slice(n).some((part) => part.trim() !== '')) {
    notes.push(
      `${param.what} are of ${String(parts.length)} panels, not ${String(n)}: ` +
        'the others are left out.',
    )
  }
  return notes.join(' ')
}

/** The values of a parameter per panel in a viewer (`usePerPanel`). */
export interface PerPanel<T> {
  /** The value of the panel of `key` (the fallback where it has none). */
  of(key: string): T
  /**
   * The value every panel has, or undefined where they differ (the controls which set them all
   * show that one, and a mixed state where there is none); the default without a panel. Values
   * are told apart by how the URL writes them.
   */
  common(): T | undefined
  /** The user's choice for the panel of `key`: shown, and reported as the URL holds it. */
  set(key: string, value: T): void
  /** The user's choice for every panel: shown, and reported as the URL holds it. */
  setAll(value: T): void
  /** Every panel's value from its own (a tag switched in all of them, each keeping the others). */
  update(next: (value: T, key: string) => T): void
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
 * chose one, the URL holds the panels' (`formatPerPanel`), told again when a panel goes, comes
 * or moves; before, nothing.
 */
export function usePerPanel<T>(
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
  const text = () => (held ? formatPerPanel(now().map((s) => param.write(s.value))) : '')
  /** The URL as last told or given. */
  let told = given() ?? ''
  /** The values of `next`; whether the view takes them otherwise (and says so). */
  function from(next: string | undefined): boolean {
    const k = keys()
    const parsed = parsePerPanel(next, k.length, (part) => param.read(part))
    slots = k.map((key, j) => ({ key, value: parsed[j] ?? param.fallback }))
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
  /** `chosen` holds for the slots it picks; shown and reported. */
  function choose(chosen: (slot: Slot<T>) => T): void {
    slots = now().map((s) => ({ key: s.key, value: chosen(s) }))
    held = true
    version.value++
    note('')
    tell()
  }
  return {
    of(key) {
      // a dependency of whoever reads it (a render): the slots change with `version`
      if (version.value < 0) return param.fallback
      const slot = now().find((s) => s.key === key)
      return slot ? slot.value : param.fallback
    },
    common() {
      if (version.value < 0) return param.fallback
      const list = now()
      const first = list[0]
      if (!first) return param.fallback
      const shown = param.write(first.value)
      return list.every((s) => param.write(s.value) === shown) ? first.value : undefined
    },
    set(key, value) {
      choose((s) => (s.key === key ? value : s.value))
    },
    setAll(value) {
      choose(() => value)
    },
    update(next) {
      choose((s) => next(s.value, s.key))
    },
  }
}
