// What a viewer keeps for its session, while one store after another opens or one live run
// after another starts: looping and the speed of playback, the edges (a mesh's, and a voxel
// store's of their own), the colormap and range mode of each variable, and the pinned points with
// their numbers. The element's root provides it
// (App.vue); a viewer without one keeps its own.
import { inject, reactive, type InjectionKey } from 'vue'
import type { ColormapName } from '../gpu/colormap'
import { DEFAULT_SPEED } from './playback'
import type { Pin } from './pins'
import type { RangeMode } from './range'

/**
 * The colormap, range mode and scale of a variable. Not the values of a fixed range: they are
 * those of one store; a variable fixed in one starts fixed in the next at the range of its first
 * frame.
 */
export interface Scale {
  colormap: ColormapName
  rangeMode: RangeMode
  /** Log (true) or linear, as the user chose; undefined: the source's default. */
  log?: boolean
}

export interface Session {
  loop: boolean
  /** Playback's speed, output times per second (one of `SPEEDS`). */
  speed: number
  /** The edges of a mesh. */
  edges: boolean
  /**
   * The edges of a voxel store's voxels: a grid to look at close up, apart from a mesh's edges
   * (where a store's voxels are too small, as fitted, the stage would say so all the time).
   */
  voxelEdges: boolean
  /** By variable key (`field:S`). */
  scales: Record<string, Scale>
  /** The pinned points, by number; undefined before the first viewer. */
  pins?: Pin[] | undefined
}

export const SESSION: InjectionKey<Session> = Symbol('voxstrata viewer session')

/**
 * A session as it starts: looping at 2 a second, a mesh's edges on, a voxel store's off, no
 * variable's scale chosen yet.
 */
export function createSession(): Session {
  return reactive({
    loop: true,
    speed: DEFAULT_SPEED,
    edges: true,
    voxelEdges: false,
    scales: {},
  })
}

/** The session provided above, else a new one. */
export function useSession(): Session {
  return inject(SESSION, createSession, true)
}
