// A brick put in an atlas by a test page as the engine's frames put it (voxel/render/engine.ts):
// uploaded, then flushed to its slot; where every staging buffer is on its way back from the GPU,
// again in the next frames.
import type { Atlas, PageTable } from '../../voxel/gpu/atlas'

/** The frames a brick waits at most for a staging buffer. */
const FRAMES = 120

/** Puts `data` as `brick` of `level` in `table`, drawn in `frame`: whether it fit. */
export async function put(
  atlas: Atlas,
  table: PageTable,
  level: number,
  brick: [number, number, number],
  data: Float32Array | 'absent',
  frame = 0,
): Promise<boolean> {
  for (let k = 0; ; k++) {
    if (atlas.upload(table, level, brick, data, frame)) {
      atlas.flush()
      return true
    }
    if (k >= FRAMES) return false
    await new Promise((done) => requestAnimationFrame(done))
  }
}
