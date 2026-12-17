// The keys of a focused canvas, alike in every view: the arrows move the view as a drag in their
// direction would (in the 2D views they pan it, in the 3D views they turn it and with Shift pan
// it), + and - zoom about the centre, Home and 0 fit or reset it. A key with Alt, Ctrl or Meta is
// left to the browser.

/** The px of a drag an arrow turns or pans the 3D view by. */
export const KEY_PX = 20
/** The share of the canvas's smaller side an arrow pans the 2D view by. */
export const KEY_PAN_SHARE = 0.1
/** The zoom of + (and of - its inverse). */
export const KEY_ZOOM = 1.1

/** What a key does to the view. */
export type ViewKey =
  /** An arrow: the direction of the drag (a unit step in x, y, CSS px axes), with Shift or not. */
  | { kind: 'move'; by: [number, number]; shift: boolean }
  /** + or -: the zoom factor, above 1 in. */
  | { kind: 'zoom'; factor: number }
  /** Home or 0: the whole scene, or the default view. */
  | { kind: 'fit' }

const ARROWS: Readonly<Record<string, [number, number]>> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
}

/** What `event` does to the view; undefined: nothing (the browser's, or another key). */
export function viewKey(event: KeyboardEvent): ViewKey | undefined {
  if (event.altKey || event.ctrlKey || event.metaKey) return undefined
  const by = ARROWS[event.key]
  if (by) return { kind: 'move', by: [by[0], by[1]], shift: event.shiftKey }
  if (event.key === '+' || event.key === '=') return { kind: 'zoom', factor: KEY_ZOOM }
  if (event.key === '-' || event.key === '_') return { kind: 'zoom', factor: 1 / KEY_ZOOM }
  if (event.key === 'Home' || event.key === '0') return { kind: 'fit' }
  return undefined
}

/** The canvas px an arrow pans the 2D view by, for a canvas of `width` x `height` CSS px. */
export function panStep(width: number, height: number): number {
  return Math.round(KEY_PAN_SHARE * Math.min(width, height))
}

/** The keys of the 2D views, as `aria-keyshortcuts` lists them. */
export const KEYS_2D = 'ArrowLeft ArrowRight ArrowUp ArrowDown + - Home 0'
/** The keys of the 3D views. */
export const KEYS_3D =
  'ArrowLeft ArrowRight ArrowUp ArrowDown Shift+ArrowLeft Shift+ArrowRight Shift+ArrowUp ' +
  'Shift+ArrowDown + - Home 0'
