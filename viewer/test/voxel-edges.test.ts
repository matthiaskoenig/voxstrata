// When the voxel engine says the voxels' edges are hidden (engine.ts `edgeNote`) and how wide a
// voxel is on the cutaway's faces (`largestOnFaces`): as the edges' shader measures it, so that the
// note and the picture agree.
import { describe, expect, test } from 'vitest'
import { eye, projMatrix, unproject, viewMatrix, type Orbit } from '../src/gpu3d/orbit'
import { multiply } from '../voxel/gpu/plane'
import type { Box3 } from '../src/slice/plane'
import { edgeNote, largestOnFaces } from '../voxel/render/engine'

const FOV_Y = Math.PI / 6
const box: Box3 = { min: [0, 0, 0], max: [1000, 1000, 400] }

/** `largestOnFaces` of `box` from `o` on a canvas of `width` x `height`, a voxel of `um`. */
function largest(o: Orbit, um: number, width = 800, height = 600): number {
  const aspect = width / height
  const m = multiply(projMatrix(o, aspect, box), viewMatrix(o))
  const through = (nx: number, ny: number) => unproject(o, aspect, box, [nx, ny, 0.5])
  return largestOnFaces(m, box, eye(o), through, um, width, height)
}

describe('edgeNote', () => {
  test('a_voxel_of_4_px_draws_its_edges_and_one_under_says_so', () => {
    const v = { view: 'slice', edges: true } as const
    expect(edgeNote(v, 0, 4)).toBe('')
    // within the shader's thousandth: a whole 4 px measured a hair under still draws
    expect(edgeNote(v, 0, 3.9999)).toBe('')
    expect(edgeNote(v, 2, 3.9)).toBe('voxel edges hidden: voxels under 4 px at level 2')
    expect(edgeNote({ ...v, edges: false }, 2, 1)).toBe('')
    expect(edgeNote({ view: 'volume', edges: true }, 2, 1)).toBe('')
  })
})

describe('largestOnFaces', () => {
  test('a_face_seen_face_on_is_its_projected_width', () => {
    // straight down onto the top face (z = 400) from 600 um above it: a voxel of 10 um is
    // 10 / 600 of the half height over tan 15 degrees, 300 px
    const o: Orbit = { target: [500, 500, 400], yaw: 0, pitch: Math.PI / 2 - 0.01, distance: 600 }
    const want = (10 * 300) / (600 * Math.tan(FOV_Y / 2))
    expect(largest(o, 10)).toBeCloseTo(want, -0.3)
  })

  test('a_face_seen_at_a_slant_is_its_widest_where_it_is_nearest', () => {
    // 30 degrees above a large face from 600 um: the rays through the canvas's bottom meet the face
    // nearer the eye and less slanted than at its centre, so its widest voxel is there: wider than
    // the voxel at the canvas's centre (600 um away, its spacing across the slant shrunk by
    // sin 30 degrees), narrower than one face-on at the eye's height over the face (300 um)
    const big: Box3 = { min: [0, 0, 0], max: [100_000, 100_000, 400] }
    const o: Orbit = { target: [50_000, 50_000, 400], yaw: 0, pitch: Math.PI / 6, distance: 600 }
    const aspect = 800 / 600
    const m = multiply(projMatrix(o, aspect, big), viewMatrix(o))
    const through = (nx: number, ny: number) => unproject(o, aspect, big, [nx, ny, 0.5])
    const px = largestOnFaces(m, big, eye(o), through, 10, 800, 600)
    const perUm = 300 / Math.tan(FOV_Y / 2)
    expect(px).toBeGreaterThan((10 * perUm * 0.5) / 600)
    expect(px).toBeLessThan((10 * perUm) / 300)
  })

  test('a_close_view_finds_the_face_through_the_canvas', () => {
    // 50 um over the middle of a large face: none of its grid of points is on the canvas, the rays
    // through the canvas meet it
    const big: Box3 = { min: [0, 0, 0], max: [100_000, 100_000, 400] }
    const o: Orbit = {
      target: [50_000, 50_000, 400],
      yaw: 0,
      pitch: Math.PI / 2 - 0.01,
      distance: 50,
    }
    const aspect = 800 / 600
    const m = multiply(projMatrix(o, aspect, big), viewMatrix(o))
    const through = (nx: number, ny: number) => unproject(o, aspect, big, [nx, ny, 0.5])
    const px = largestOnFaces(m, big, eye(o), through, 10, 800, 600)
    expect(px).toBeGreaterThan(100)
    expect(Number.isFinite(px)).toBe(true)
  })
})
