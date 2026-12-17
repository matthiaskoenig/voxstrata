// The one viewer's shell (index.html, ResultViewer.vue) on result/5 stores of the voxel engine
// (scripts/fixture-voxel.ts) served over HTTP, in Chromium with WebGPU (SwiftShader, as CI): a
// voxel store opens as a 3D FEM result does, on its slice at mid-height, its images the chips of
// the FEM viewer's variables; its panels draw through the one voxel engine of the page in the 2D
// slice and in the 3D volume and iso modes, share the time and the camera, and restore from the
// URL alone; a z slice is the FEM picture (y downwards); a brick that fails is said. A click pins
// a point of the grid, in um, marked in every panel (hollow off the slice, hidden behind the
// volume in 3D); one beyond the grid is refused with a note; its time course loads the time shown
// first and names the level it is read at. The play bar
// plays a voxel store as an FEM result, on the voxel engine's clock and plan: at its speed, in a
// loop, a step only once its time has arrived, slower where the store cannot keep up, said. The
// Lines bar draws the pressure lines and the flow on a slice, and the vessel trees in 3D: per
// panel as tubes or lines, by their lumen or tree, the trees shown at their opacity.
import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'
import { PNG } from 'pngjs'
import {
  exampleProvenance,
  fixtureVoxel,
  flatFixture,
  flatValue,
  GED_INFO,
  MRI_INFO,
  type FieldFixture,
  type PropertyFixture,
  type VoxelFixture,
} from '../scripts/fixture-voxel'
import { serve, type Served } from '../scripts/serve'
import { colormaps, sampleColormap, tableStep } from '../src/gpu/colormap'
import { EDGE_STYLE, TAG_COLOURS, TAG_HALO, tagColour } from '../src/gpu/style'
import { View } from '../src/gpu/view'
import { fromPicture, planeBounds, toPicture, type Box3 } from '../src/slice/plane'
import { DOUBLE_MS } from '../src/ui/view3d'
import type { Provenance } from '../voxel/store/meta'

/** The value of every image of the fixture: exact in float32 for its small integers. */
const value = (level: number, t: number, x: number, y: number, z: number): number =>
  1 + level * 1000 + t * 100 + x + 3 * y + 7 * z

type Vec3 = [number, number, number]

const DIMS: Vec3 = [128, 64, 8]
/** The tags of tagged.zarr. */
const TAGGED = ['portal_wall', 'central_wall']
const VOXEL_UM = 10
const BOX: Box3 = {
  min: [0, 0, 0],
  max: [DIMS[0] * VOXEL_UM, DIMS[1] * VOXEL_UM, DIMS[2] * VOXEL_UM],
}

/**
 * The images of a run of the gadoxetate model with its perfusion, a zonation and vessel trees, and
 * its totals, as the engine writes them for every run it finishes (a store without them asks for
 * them in vain, which the browser logs).
 */
function fixture(dims: [number, number, number] = DIMS): VoxelFixture {
  return {
    grid: { minUm: [0, 0, 0], voxelUm: VOXEL_UM, dims },
    times: [0, 60, 120],
    totals: {
      time: [0, 60, 120],
      series: { 'ged.amount.blood': [0, 1e12, 2e12] },
      units: { 'ged.amount.blood': 'mM um^3' },
    },
    fields: [
      { name: 'ged', levels: 2, value, units: 'mM' },
      { name: 'ged_bile', levels: 2, value, units: 'mM' },
      { name: 'cells.ged', levels: 2, value, units: 'mM' },
      { name: 'mri', levels: 2, value: (_level, _t, x) => 0.2 + 0.001 * x },
    ],
    properties: [
      { name: 'pressure', levels: 2, value: (_level, x) => 400 + x, units: 'Pa' },
      { name: 'velocity_x', levels: 2, value: () => 3, units: 'um/s' },
      { name: 'velocity_y', levels: 2, value: () => 1, units: 'um/s' },
      { name: 'velocity_z', levels: 2, value: () => 0.5, units: 'um/s' },
      { name: 'zonation', levels: 2, value: (_level, x) => x / 128 },
    ],
    vessels: {
      start: [0, 0, 40, 600, 300, 40],
      end: [600, 300, 40, 1200, 600, 40],
      radius: [20, 10],
      tree: [0, 2],
      trees: ['A', 'P', 'V', 'B'],
      // the lumen of every field, as the engine writes it
      values: Object.fromEntries(
        ['ged', 'ged_bile', 'cells.ged', 'mri'].map((name) => [
          name,
          (t: number, i: number) => t + i,
        ]),
      ),
    },
  }
}

/**
 * The property `lumen_fraction` of `levels` levels of a store whose field has no value in a
 * vessel's lumen, as the engine writes it: above 0 where `lumen` holds of a voxel of a level (the
 * voxels' mask then says a lumen, which the cutaway draws grey at its floor), else 0.
 */
function lumenFraction(
  levels: number,
  lumen: (level: number, x: number, y: number, z: number) => boolean,
): PropertyFixture {
  return {
    name: 'lumen_fraction',
    levels,
    value: (level, x, y, z) => (lumen(level, x, y, z) ? 1 : 0),
  }
}

/** The inputs the recorded store holds: its cell model's copy is missing, as a damaged store's. */
const STORED_INPUTS = {
  'inputs/voxel.study.json': '{"version": "study/1", "scene": "voxel.scene.json"}\n',
  'inputs/voxel.scene.json': '{"version": "scene/1"}\n',
  'inputs/study.resolved.json': '{"version": "study/1", "time": {"end": 600}}\n',
}

let dir: string
let server: Served
/**
 * The same directory, `decades.zarr`'s coarsest bricks of ged held back until one of its finer
 * bricks has been answered (`fineAnswered`): its sample, and so its range, decided after the
 * panel's own bricks have arrived.
 */
let sampled: Served
/** Answered once a brick of the panel's own level of decades.zarr's ged has been answered. */
let fineAnswered = Promise.resolve()
let answerFine: () => void = () => undefined
/** Every brick of deep.zarr waits for this, where a test holds them. */
let deepHeld = Promise.resolve()

test.beforeAll(async () => {
  dir = await mkdtemp(join(tmpdir(), 'voxstrata-shell-voxel-'))
  await fixtureVoxel(join(dir, 'a.zarr'), fixture())
  // An unchanged cell fraction under a flux that reverses direction, then vanishes.
  const axes = ['x', 'y', 'z']
  await fixtureVoxel(join(dir, 'bath.zarr'), {
    grid: { minUm: [0, 0, 0], voxelUm: VOXEL_UM, dims: [32, 32, 8] },
    times: [0, 60, 120],
    fields: [
      { name: 'cells.f', levels: 2, value: (_level, _t, x) => x / 32 },
      ...axes.map((axis) => ({
        name: `flux.S.${axis}`,
        levels: 2,
        units: 'mM um/s',
        value: (_level: number, t: number) => (axis === 'x' ? ([1, -1, 0][t] ?? 0) : 0),
      })),
    ],
    properties: axes.map((axis) => ({
      name: `velocity_${axis}`,
      levels: 2,
      units: 'um/s',
      value: () => 0,
    })),
    totals: {
      time: [0, 60, 120],
      series: { 'S.amount.blood': [0, 1, 1], 'S.inflow.bath': [0, 1, 1] },
      units: { 'S.amount.blood': 'mM um^3', 'S.inflow.bath': 'mM um^3' },
      // as the engine names a bath's totals: its blood phase is the extracellular fluid
      longNames: { 'S.amount.blood': 'S in the extracellular fluid' },
    },
  })
  // the values alike at every level (a gradient along x in um, the highest at x = 0): a moving
  // view's coarser levels draw the volume as at rest
  const even = fixture()
  await fixtureVoxel(join(dir, 'even.zarr'), {
    ...even,
    fields: even.fields.map((f) => ({
      ...f,
      value: (level: number, _t: number, x: number) => 10 - 0.05 * (x + 0.5) * 2 ** level,
    })),
  })
  // a store whose domain covers every voxel: every brick of its voxels' mask is written
  // with a lumen fraction above 0 in a corner and a bead (a region tag) on x 200 to 400 um, y
  // 200 to 400 um: lumens the cutaway reads from the mask, and an outline
  const domained = fixture()
  await fixtureVoxel(join(dir, 'domained.zarr'), {
    ...domained,
    properties: [
      ...(domained.properties ?? []),
      lumenFraction(2, (level, x, y) => x < 4 / 2 ** level && y < 4 / 2 ** level),
    ],
    domain: { inside: () => true, levels: 2 },
    tags: {
      names: ['bead'],
      kinds: ['region'],
      levels: 2,
      bits: (x, y) => (x >= 20 && x < 40 && y >= 20 && y < 40 ? 1 : 0),
    },
  })
  // the same without a lumen or a tag (a bath's): its lumen fraction 0 throughout
  await fixtureVoxel(join(dir, 'lumenless.zarr'), {
    ...domained,
    properties: [...(domained.properties ?? []), lumenFraction(2, () => false)],
    domain: { inside: () => true, levels: 2 },
  })
  // a store whose coarse chunk of the first time does not decode (a damaged file)
  await fixtureVoxel(join(dir, 'broken.zarr'), fixture())
  // a lumen without values: x from 600 to 700 um of ged has none (NaN) at level 0
  const lumen = fixture()
  await fixtureVoxel(join(dir, 'lumen.zarr'), {
    ...lumen,
    fields: lumen.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) =>
              level === 0 && x >= 60 && x < 70 ? NaN : value(level, t, x, y, z),
          }
        : f,
    ),
    properties: [
      ...(lumen.properties ?? []),
      lumenFraction(2, (level, x) => (level === 0 ? x >= 60 && x < 70 : x >= 30 && x < 35)),
    ],
  })
  // a lumen at every level: x from 600 to 700 um of ged has no value (NaN)
  const hollow = fixture()
  await fixtureVoxel(join(dir, 'hollow.zarr'), {
    ...hollow,
    fields: hollow.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) => {
              const um = (x + 0.5) * VOXEL_UM * 2 ** level
              return um >= 600 && um < 700 ? NaN : value(level, t, x, y, z)
            },
          }
        : f,
    ),
    properties: [
      ...(hollow.properties ?? []),
      lumenFraction(2, (level, x) => {
        const um = (x + 0.5) * VOXEL_UM * 2 ** level
        return um >= 600 && um < 700
      }),
    ],
  })
  await writeFile(join(dir, 'broken.zarr', 'fields', 'ged', '1', 'c', '0', '0', '0', '0'), 'nope')
  // 12 times 10 s apart on a small grid: quick frames on SwiftShader
  const small: [number, number, number] = [80, 70, 30]
  await fixtureVoxel(join(dir, 'long.zarr'), {
    ...fixture(small),
    times: Array.from({ length: 12 }, (_, t) => 10 * t),
  })
  // three levels of 256 x 192 x 8 voxels: a z slice wants 12 bricks an image at level 0, 4 at
  // level 1 and 1 at level 2 (playback's levels to choose from)
  const deep = fixture([256, 192, 8])
  await fixtureVoxel(join(dir, 'deep.zarr'), {
    ...deep,
    times: Array.from({ length: 6 }, (_, t) => 10 * t),
    fields: deep.fields.map((f) => ({ ...f, levels: 3 })),
    properties: (deep.properties ?? []).map((f) => ({ ...f, levels: 3 })),
  })
  // 120 times on a small grid: courses whose points lie closer than the pointer's targets
  await fixtureVoxel(join(dir, 'many.zarr'), {
    grid: { minUm: [0, 0, 0], voxelUm: 10, dims: [16, 16, 4] },
    times: Array.from({ length: 120 }, (_, t) => 10 * t),
    fields: [{ name: 'ged', levels: 1, value, units: 'mM' }],
    // the totals of the run, as the engine writes them (a store without them asks in vain)
    totals: {
      time: [0, 1190],
      series: { 'ged.amount.blood': [0, 1e12] },
      units: { 'ged.amount.blood': 'mM um^3' },
    },
  })
  // a dose: nothing at the first time, the most at the third, less after it
  const dose = fixture(small)
  const peak = [0, 2, 5, 1]
  await fixtureVoxel(join(dir, 'dose.zarr'), {
    ...dose,
    times: [0, 60, 120, 180],
    fields: dose.fields.map((f) =>
      f.name === 'ged' ? { ...f, value: (_level, t, x) => (peak[t] ?? 0) * (1 + 0.01 * x) } : f,
    ),
  })
  // a field written at the first time only, the store finished (`voxel-app.spec.ts`'s flow.zarr)
  const gap = fixture(small)
  await fixtureVoxel(join(dir, 'gap.zarr'), {
    ...gap,
    fields: [
      ...gap.fields,
      { name: 'early', levels: 2, value, written: (_level, t) => t === 0, units: 'mM' },
    ],
  })
  // two straight vessels along x in the plane z = 150 um, of pieces in a line: of radius 20 um at
  // y = 250 um (tree A; x 150, 400, 650, 1000 and 1200 um, past the grid's 800, its last piece
  // wholly outside), their lumen far above any value of the field; and of 10 um at y = 450 um
  // (tree V; x 150, 300, 450 and 650 um), the lumen of its first piece below the field's values,
  // of its second none, of its third far above (`voxel-app.spec.ts`'s tubes.zarr)
  const tubes = (values: (t: number, i: number) => number) => ({
    start: [150, 400, 650, 1000, 150, 300, 450].flatMap((x, i) => [x, i < 4 ? 250 : 450, 150]),
    end: [400, 650, 1000, 1200, 300, 450, 650].flatMap((x, i) => [x, i < 4 ? 250 : 450, 150]),
    radius: [20, 20, 20, 20, 10, 10, 10],
    tree: [0, 0, 0, 0, 2, 2, 2],
    trees: ['A', 'P', 'V', 'B'],
    values: Object.fromEntries(
      ['ged', 'ged_bile', 'cells.ged', 'mri'].map((name) => [name, values]),
    ),
  })
  await fixtureVoxel(join(dir, 'tubes.zarr'), {
    ...fixture(small),
    vessels: tubes((_t, i) => (i === 4 ? 0 : i === 5 ? NaN : 1e9)),
  })
  // the same vessels in their lumens: ged has no value within a vessel's radius of its axis, at
  // every level, a voxel which meets the lumen (the lumen of tree A's 20 um around y = 250, of
  // tree V's 10 um around y = 450)
  const lumens = fixture(small)
  const inLumen = (level: number, x: number, y: number, z: number) => {
    const size = VOXEL_UM * 2 ** level
    const at = (i: number) => (i + 0.5) * size
    const [ux, uy, uz] = [at(x), at(y), at(z)]
    return (
      (ux >= 150 && Math.hypot(uy - 250, uz - 150) < 20 + size / 2) ||
      (ux >= 150 && ux <= 650 && Math.hypot(uy - 450, uz - 150) < 10 + size / 2)
    )
  }
  await fixtureVoxel(join(dir, 'lumens.zarr'), {
    ...lumens,
    fields: lumens.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) =>
              inLumen(level, x, y, z) ? NaN : value(level, t, x, y, z),
          }
        : f,
    ),
    properties: [...(lumens.properties ?? []), lumenFraction(2, inLumen)],
    vessels: tubes((_t, i) => (i === 4 ? 0 : i === 5 ? NaN : 1e9)),
  })
  // tree A's vessel in its lumen as in lumens.zarr, and 110 um under it in the tissue, across it,
  // a vessel of tree V (x = 525 um, z = 40 um) whose lumen the field does not hold
  const xray = fixture(small)
  const inA = (level: number, x: number, y: number, z: number) => {
    const size = VOXEL_UM * 2 ** level
    const at = (i: number) => (i + 0.5) * size
    return at(x) >= 150 && Math.hypot(at(y) - 250, at(z) - 150) < 20 + size / 2
  }
  await fixtureVoxel(join(dir, 'xray.zarr'), {
    ...xray,
    fields: xray.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) =>
              inA(level, x, y, z) ? NaN : value(level, t, x, y, z),
          }
        : f,
    ),
    properties: [...(xray.properties ?? []), lumenFraction(2, inA)],
    vessels: {
      start: [150, 250, 150, 525, 150, 40],
      end: [800, 250, 150, 525, 350, 40],
      radius: [20, 5],
      tree: [0, 2],
      trees: ['A', 'P', 'V', 'B'],
      values: Object.fromEntries(
        ['ged', 'ged_bile', 'cells.ged', 'mri'].map((name) => [name, () => 1e9]),
      ),
    },
  })
  // a lumen above the plane z = 160 um only (z 160 to 200 um, y 200 to 300 um, x from 150 um),
  // tissue below it, and in the tissue's first voxel under the plane a thin vessel of tree A
  // (z = 155 um): a cut at z = 160 lies on the voxels' border, its face samples the lumen above it
  const rim = fixture(small)
  const inRim = (level: number, x: number, y: number, z: number) => {
    const size = VOXEL_UM * 2 ** level
    const at = (i: number) => (i + 0.5) * size
    return at(x) >= 150 && at(y) >= 200 && at(y) < 300 && at(z) >= 160 && at(z) < 200
  }
  await fixtureVoxel(join(dir, 'rim.zarr'), {
    ...rim,
    fields: rim.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) =>
              inRim(level, x, y, z) ? NaN : value(level, t, x, y, z),
          }
        : f,
    ),
    properties: [...(rim.properties ?? []), lumenFraction(2, inRim)],
    vessels: {
      start: [150, 250, 155],
      end: [800, 250, 155],
      radius: [2],
      tree: [0],
      trees: ['A', 'P', 'V', 'B'],
      values: Object.fromEntries(
        ['ged', 'ged_bile', 'cells.ged', 'mri'].map((name) => [name, () => 1e9]),
      ),
    },
  })
  // a shaft: a grid 64 x 64 voxels wide and 640 deep, ged without a value from z = 400 to 6000 um
  // over all of it (its chunks there not written), tissue below and above; in the shaft, 5300 um
  // under a cut at z = 5900 um (530 voxels, past the most cells a lumen's floor is looked for in),
  // a thin vessel of tree A at z = 600 um
  const shaft = fixture([64, 64, 640])
  const hollowAt = (um: number) => um >= 400 && um < 6000
  await fixtureVoxel(join(dir, 'shaft.zarr'), {
    ...shaft,
    times: [0],
    totals: {
      time: [0],
      series: { 'ged.amount.blood': [0] },
      units: { 'ged.amount.blood': 'mM um^3' },
    },
    fields: shaft.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level: number, t: number, x: number, y: number, z: number) =>
              hollowAt((z + 0.5) * VOXEL_UM * 2 ** level) ? NaN : value(level, t, x, y, z),
            chunk: (level: number, _t: number, _cx: number, _cy: number, cz: number) => {
              const edge = 64 * VOXEL_UM * 2 ** level
              return !(hollowAt(cz * edge) && hollowAt((cz + 1) * edge - 1))
            },
          }
        : { ...f, chunk: () => false },
    ),
    properties: [
      lumenFraction(2, (level, _x, _y, z) => hollowAt((z + 0.5) * VOXEL_UM * 2 ** level)),
    ],
    vessels: {
      start: [0, 320, 600],
      end: [640, 320, 600],
      radius: [2],
      tree: [0],
      trees: ['A', 'P', 'V', 'B'],
      values: Object.fromEntries(
        ['ged', 'ged_bile', 'cells.ged', 'mri'].map((name) => [name, () => 1e9]),
      ),
    },
  })
  // the same vessels over a field the store holds no chunk of: nothing but the tubes
  const empty = fixture(small)
  await fixtureVoxel(join(dir, 'tubes-only.zarr'), {
    ...empty,
    fields: empty.fields.map((f) => (f.name === 'ged' ? { ...f, chunk: () => false } : f)),
    vessels: tubes(() => 1e9),
  })
  // a run before the velocities were stored: its pressure alone
  const still = fixture(small)
  await fixtureVoxel(join(dir, 'still.zarr'), {
    ...still,
    properties: (still.properties ?? []).filter((p) => !p.name.startsWith('velocity')),
  })
  // a store with two tags, each a region of voxels: a block of portal wall (bit 0) of x 200 to
  // 400 um, y 200 to 400 um, one of central wall (bit 1) of x 800 to 1000 um, y 200 to 400 um,
  // every z
  await fixtureVoxel(join(dir, 'tagged.zarr'), {
    ...fixture(),
    tags: {
      names: TAGGED,
      kinds: ['region', 'region'],
      levels: 2,
      bits: (x, y) =>
        y >= 20 && y < 40 ? (x >= 20 && x < 40 ? 1 : x >= 80 && x < 100 ? 2 : 0) : 0,
    },
  })
  // a store without vessels
  const plain = fixture(small)
  delete plain.vessels
  await fixtureVoxel(join(dir, 'plain.zarr'), plain)
  // a 2D lobule's store, one voxel thick along z and without vessels; a store one voxel thick
  // along x
  await fixtureVoxel(join(dir, 'flat.zarr'), flatFixture())
  // far from the origin: coordinates of five digits
  await fixtureVoxel(join(dir, 'far.zarr'), {
    ...fixture(small),
    grid: { minUm: [30000, 40000, 10000], voxelUm: VOXEL_UM, dims: small },
  })
  // a small one: 16 x 16 x 1 voxels of 10 um
  await fixtureVoxel(join(dir, 'flat16.zarr'), flatFixture({ dims: [16, 16] }))
  // the same lobule with the images every run writes beside its fields: its pressure (a value in
  // the veins too), its tissue's fraction (0 past the tissue) and an MRI signal (one past the
  // tissue too, none in the veins)
  await fixtureVoxel(join(dir, 'lobule.zarr'), flatFixture({ images: true }))
  await fixtureVoxel(join(dir, 'flat-x.zarr'), fixture([1, 64, 8]))
  // a field whose bulk lies from 0.1 to 0.5 but one voxel, far from the vessels, at 1e-40 at
  // every time (as set 100 at 100 um): its stored ranges span 40 decades at each time
  const remote = fixture(small)
  await fixtureVoxel(join(dir, 'remote.zarr'), {
    ...remote,
    fields: remote.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level, _t, x, y, z) =>
              level === 0 && x === 79 && y === 69 && z === 29 ? 1e-40 : 0.1 + 0.005 * x,
          }
        : f,
    ),
  })
  // a field which grows over time, 0 at one voxel: its log range from 0 starts at the bulk's low
  // end, of the last time written whatever time the session opened at
  const growing = fixture(small)
  await fixtureVoxel(join(dir, 'growing.zarr'), {
    ...growing,
    fields: growing.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level, t, x, y, z) =>
              level === 0 && x === 79 && y === 69 && z === 29 ? 0 : (t + 1) * (0.1 + 0.005 * x),
          }
        : f,
    ),
  })
  // a field over six decades along x: its default range log, once its sample is in
  const decades = fixture(small)
  await fixtureVoxel(join(dir, 'decades.zarr'), {
    ...decades,
    fields: decades.fields.map((f) =>
      f.name === 'ged'
        ? {
            ...f,
            value: (level, t, x) =>
              (t + 1) * 1e-6 * 10 ** ((6 * Math.min(x * 2 ** level, 79)) / 79),
          }
        : f,
    ),
  })
  // the time courses of the run's totals, over times of their own between the output times
  await fixtureVoxel(join(dir, 'totals.zarr'), {
    ...fixture(small),
    totals: {
      time: [0, 30, 60, 90, 120],
      // an amount as the engine writes it, in mM um^3 (amol): 20.3 umol at the end
      series: {
        'ged_bile.outflow.B_root': [0, 5e12, 1e13, 1.5e13, 2.03e13],
        'ged.residual': [0, 0, 0, 0, 0],
      },
      units: { 'ged_bile.outflow.B_root': 'mM um^3', 'ged.residual': '1' },
    },
  })
  // a store with the record of its run, its images described, its inputs stored; as the engine
  // writes them, its arrays have no units of their own (the descriptions have them)
  const recorded = fixture(small)
  const described = {
    ...recorded,
    fields: recorded.fields.map((f) => {
      const image: FieldFixture = { ...f, info: f.name === 'mri' ? MRI_INFO : GED_INFO }
      delete image.units
      return image
    }),
  }
  await fixtureVoxel(join(dir, 'recorded.zarr'), {
    ...described,
    provenance: exampleProvenance(recorded.grid),
    inputs: STORED_INPUTS,
  })
  // a record with damaged sections: the composition lacks its pieces, the engine's cuda is text
  const damaged = exampleProvenance(recorded.grid) as unknown as Record<
    string,
    Record<string, unknown>
  >
  delete damaged.composition?.pieces
  if (damaged.engine) damaged.engine.cuda = 'yes'
  await fixtureVoxel(join(dir, 'damaged.zarr'), {
    ...described,
    provenance: damaged as unknown as Provenance,
  })
  server = await serve(dir)
  // the sample's bricks (the coarsest, level 1) of decades.zarr's ged are answered after one of
  // the panel's own (level 0): a state, not a delay, which a loaded machine could outrun
  sampled = await serve(dir, {
    before: async (path) => {
      if (path.includes('/deep.zarr/') && path.includes('/c/')) await deepHeld
      if (!path.includes('/decades.zarr/fields/ged/')) return
      if (path.includes('/ged/1/c/')) await fineAnswered
      // once this response has left
      else setTimeout(answerFine, 0)
    },
  })
})

test.afterAll(async () => {
  await server.close()
  await sampled.close()
  await rm(dir, { recursive: true, force: true })
})

let errors: string[] = []
test.beforeEach(({ page }) => {
  errors = []
  page.on('console', (message) => {
    // a store without vessels (a lobule's): the browser logs the 404 of their group, which the
    // viewer reads as none
    const absent = message.location().url.includes('/vessels/') && /\b404\b/.test(message.text())
    if (message.type() === 'error' && !absent) errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(String(error)))
})
test.afterEach(() => {
  expect(errors).toEqual([])
})

const CANVAS = '.voxel-view canvas'
const viewer = (page: Page): Locator => page.locator('.viewer')

/** Opens the app on `store` with `query` (`&vars=...`), the panels drawn as `drawn` says. */
async function open(
  page: Page,
  query = '',
  drawn = 'field:ged@2',
  store = 'a.zarr',
): Promise<void> {
  await page.goto(`/?result=${encodeURIComponent(`${server.url}${store}`)}&budget=64${query}`)
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, drawn)
}

/** Waits until the panels show `drawn` (`field:ged@1 cells:ged@1`) and nothing loads. */
async function settled(page: Page, drawn: string): Promise<void> {
  await expect(viewer(page)).toHaveAttribute('data-drawn', drawn, { timeout: 30_000 })
  await expect(viewer(page)).toHaveAttribute('data-busy', 'false', { timeout: 30_000 })
}

async function shot(page: Page, panel = 0): Promise<PNG> {
  return PNG.sync.read(await page.locator(CANVAS).nth(panel).screenshot({ animations: 'disabled' }))
}

function pixel(png: PNG, [x, y]: [number, number]): [number, number, number] {
  const i = 4 * (Math.round(y) * png.width + Math.round(x))
  return [png.data[i] ?? 0, png.data[i + 1] ?? 0, png.data[i + 2] ?? 0]
}

const timeSlider = (page: Page): Locator => page.getByRole('slider', { name: 'Time' })

test('a_phase_image_keeps_its_flux_overlay_in_step_and_reports_zero_velocity', async ({ page }) => {
  await open(page, '&vars=cells.f&vectors=flux.S&time=0', 'cells:f@0', 'bath.zarr')
  const vectors = page.getByRole('combobox', { name: 'Vectors' })
  await expect(vectors).toHaveValue('flux.S')
  await expect(page.getByRole('heading', { name: 'S flux (mM µm/s)' })).toBeVisible()
  // the vectors chosen draw in place of the Lines bar's flow, whose legend shows none
  const flowArrows = page.getByRole('checkbox', { name: 'Flow arrows' })
  await expect(flowArrows).toBeDisabled()
  await expect(page.getByRole('checkbox', { name: 'Flow lines' })).toBeDisabled()
  await expect(page.locator('.flow-legend')).toHaveCount(1)
  await expect(page.locator('.total-name').first()).toHaveText('S in the extracellular fluid')
  const start = await shot(page)
  await page.evaluate(() => window.voxelEngine?.setTime(1))
  await settled(page, 'cells:f@1')
  // Only the vector direction changes between these times.
  await expect.poll(async () => !(await shot(page)).data.equals(start.data)).toBe(true)
  await page.evaluate(() => window.voxelEngine?.setTime(2))
  await settled(page, 'cells:f@2')
  await expect(page.getByText('S flux is zero', { exact: false })).toBeVisible()
  await vectors.selectOption('velocity')
  await expect(page.getByText('Fluid velocity is zero', { exact: false })).toBeVisible()
  expect(new URL(page.url()).searchParams.get('vectors')).toBe('velocity')
  await vectors.selectOption('')
  await expect(page.getByText('Fluid velocity is zero', { exact: false })).toHaveCount(0)
  // off has a word of its own, so that a page whose viewer draws vectors keeps them off
  expect(new URL(page.url()).searchParams.get('vectors')).toBe('off')
  // the bath's velocity is zero everywhere: the Lines bar's flow stays off, saying why
  await expect(flowArrows).toBeDisabled()
  await expect(page.locator('label', { has: flowArrows })).toHaveAttribute(
    'title',
    /velocity is zero throughout/,
  )
})

test('a_voxel_store_opens_on_its_slice_at_mid_height', async ({ page }) => {
  await open(page)
  // 8 layers of 10 um: the plane z = 40 um
  await expect(viewer(page)).toHaveAttribute('data-drawn-slice', 'z:40')
  await expect(page.locator(CANVAS)).toHaveCount(1)
  await expect(page.locator('.chip')).toHaveCount(1)
  await expect(page.locator('.chip[data-layer="field:ged"]')).toHaveCount(1)
  // the slice bar: the 2D slice, the 3D view offers a mesh's modes and opens on the cutaway
  await page.getByRole('radio', { name: '3D view' }).click()
  await expect(page.getByLabel('3D mode').locator('option')).toHaveText([
    'Cutaway',
    'Iso-surfaces',
    'Volume',
  ])
  await expect(page.getByLabel('3D mode')).toHaveValue('cutaway')
  await settled(page, 'field:ged@2')
})

test('four_panels_at_1400_x_900_keep_their_legends_within_the_side_panel', async ({ page }) => {
  // four legends with their iso levels and the probe: the side panel scrolls on its own where they
  // are taller than it (the page does not), and the last legend scrolled to lies whole within it,
  // the time bar still on the page; the time course is offered below them, asking for points
  await page.setViewportSize({ width: 1400, height: 900 })
  await open(
    page,
    '&view=3d&mode=iso&vars=ged,cells.ged,ged_bile,mri',
    ['field:ged@2', 'cells:ged@2', 'field:ged_bile@2', 'imaging:mri@2'].join(' '),
  )
  await expect(page.getByRole('region', { name: 'Time course' })).toHaveCount(1)
  // the iso mode reads a surface only
  await expect(page.getByText('Point at a surface')).toBeVisible()
  await page.locator('.legends > *').last().scrollIntoViewIfNeeded()
  const box = await page.evaluate(() => {
    const root = document.querySelector('voxstrata-viewer')?.shadowRoot ?? document
    const side = root.querySelector('.side')
    const last = root.querySelector('.legends > :last-child')
    const slider = root.querySelector('input[aria-label="Time"]')
    if (!side || !last || !slider) throw new Error('no side panel')
    const s = side.getBoundingClientRect()
    const l = last.getBoundingClientRect()
    return {
      side: [s.top, s.bottom],
      last: [l.top, l.bottom],
      slider: slider.getBoundingClientRect().bottom,
      page: document.documentElement.scrollHeight,
    }
  })
  expect(box.page).toBeLessThanOrEqual(900)
  expect(box.last[0]).toBeGreaterThanOrEqual(box.side[0] ?? 0)
  // within a part of a px: the side panel scrolls by whole px, its rows lie on fractions of one
  expect(box.last[1]).toBeLessThanOrEqual((box.side[1] ?? 0) + 0.5)
  expect(box.side[1]).toBeLessThanOrEqual(900)
  expect(box.slider).toBeLessThanOrEqual(900)
})

test('the_3d_view_keeps_its_height_whatever_variable_the_panel_shows', async ({ page }) => {
  // at 900 px the tool bar wraps; a variable's list as wide as its longest choice, whichever is
  // chosen, so that the rows of the tool bar, and with them the 3D canvas, stay as they are when
  // another variable of another name's width is shown (ged, then pressure)
  await page.setViewportSize({ width: 900, height: 900 })
  await open(page, '&view=3d&time=0', 'field:ged@0')
  const height = async () => (await page.locator(CANVAS).first().boundingBox())?.height ?? 0
  const before = await height()
  await page.getByRole('combobox', { name: 'Variable of panel 1' }).selectOption('flow:pressure')
  await settled(page, 'flow:pressure')
  expect(await height()).toBe(before)
})

test('a_long_total_name_is_shown_whole_in_the_legend', async ({ page }) => {
  // the bath's amount, `S in the extracellular fluid`, at 900 px: its name wraps in the legend
  // rather than being cut with an ellipsis
  await page.setViewportSize({ width: 900, height: 900 })
  await open(page, '&vars=cells.f&time=0', 'cells:f@0', 'bath.zarr')
  const name = page.locator('.total-name').first()
  await expect(name).toHaveText('S in the extracellular fluid')
  const cut = await name.evaluate((e) => e.scrollWidth > e.clientWidth + 0.5)
  expect(cut).toBe(false)
})

test('a_legend_s_info_button_follows_its_name_also_where_it_wraps', async ({ page }) => {
  // the `i` follows the end of a legend's name on the name's last line: ged's title given room
  // for its whole name on one line, cells.ged's too little for `cells.ged (mM)` with its `i`
  // (the wider of `cells.ged` and `(mM) i`), so that it wraps whatever the fonts' widths
  await page.setViewportSize({ width: 900, height: 900 })
  await open(page, '&vars=ged,cells.ged', 'field:ged@2 cells:ged@2')
  const places = await page.evaluate(async () => {
    const root = document.querySelector('voxstrata-viewer')?.shadowRoot ?? document
    const legends = [...root.querySelectorAll('.legend')]
    const parts = legends.map((legend) => {
      const title = legend.querySelector<HTMLElement>('.title')
      const name = legend.querySelector('.heading')
      const units = legend.querySelector('.units')
      const button = legend.querySelector('.info-button')
      const label = name?.firstChild
      if (!title || !name || !units || !button || !label) throw new Error('no title parts')
      return { title, name, units, button, label }
    })
    // the widths of the name, its units and the `i` (with its margin), on one line
    const widths = parts.map(({ title, units, button, label }) => {
      title.style.flex = 'none'
      title.style.width = 'max-content'
      const range = document.createRange()
      range.selectNodeContents(label)
      const width = (rects: DOMRectList) => [...rects].reduce((sum, r) => sum + r.width, 0)
      const margin = parseFloat(getComputedStyle(button).marginLeft)
      return {
        label: width(range.getClientRects()),
        units: width(units.getClientRects()),
        button: button.getBoundingClientRect().width + margin,
      }
    })
    const [ged, cells] = widths
    const [gedTitle, cellsTitle] = parts.map((p) => p.title)
    if (!ged || !cells || !gedTitle || !cellsTitle) throw new Error('not two legends')
    gedTitle.style.width = `${String(ged.label + ged.units + ged.button + 4)}px`
    cellsTitle.style.width = `${String(Math.max(cells.label, cells.units + cells.button) + 4)}px`
    await new Promise(requestAnimationFrame)
    return parts.map(({ name, button }) => {
      const range = document.createRange()
      range.selectNodeContents(name)
      const boxes = [...range.getClientRects()]
      // the boxes of the name's last line: its end, and its middle
      const bottom = Math.max(...boxes.map((r) => r.bottom))
      const last = boxes.filter((r) => r.bottom > bottom - 2)
      const end = Math.max(...last.map((r) => r.right))
      const middle = (Math.min(...last.map((r) => r.top)) + bottom) / 2
      const b = button.getBoundingClientRect()
      return {
        name: name.textContent.trim(),
        lines: new Set(boxes.map((r) => Math.round(r.bottom))).size,
        gap: b.left - end,
        middle: (b.top + b.bottom) / 2 - middle,
      }
    })
  })
  expect(places.map((p) => p.name)).toEqual(['ged (mM)', 'cells.ged (mM)'])
  // ged's on one line, cells.ged's wrapped: `(mM)` and the `i` on its second
  expect(places.map((p) => p.lines)).toEqual([1, 2])
  for (const p of places) {
    expect(p.gap).toBeGreaterThanOrEqual(0)
    expect(p.gap).toBeLessThanOrEqual(8)
    expect(Math.abs(p.middle)).toBeLessThanOrEqual(4)
  }
})

test('the_variables_of_a_voxel_store_are_chips_grouped_as_for_fem', async ({ page }) => {
  await open(page)
  await page.getByRole('button', { name: 'Add variable' }).click()
  const groups = page.getByRole('menu', { name: 'Variables to add' }).getByRole('group')
  // grouped as the FEM viewer's: its perfusion's group is the flow of the voxel store
  await expect(groups.locator('.menu-heading')).toHaveText([
    'Fields',
    'Cell values',
    'Imaging',
    'Perfusion',
    'Properties',
  ])
  const items = (name: string) => page.getByRole('group', { name }).getByRole('menuitem')
  await expect(items('Fields')).toHaveText(['ged_bile (mM)'])
  await expect(items('Cell values')).toHaveText(['cells.ged (mM)'])
  await expect(items('Imaging')).toHaveText(['mri'])
  await expect(items('Perfusion')).toHaveText([
    'pressure (Pa)',
    'velocity_x (µm/s)',
    'velocity_y (µm/s)',
    'velocity_z (µm/s)',
  ])
  await expect(items('Properties')).toHaveText(['zonation'])
  await items('Imaging').getByText('mri').click()
  await settled(page, 'field:ged@2 imaging:mri@2')
  expect(new URL(page.url()).searchParams.get('vars')).toBe('ged,mri')
  await expect(page.locator(CANVAS)).toHaveCount(2)
})

test('a_turning_volume_draws_its_tubes_with_the_volume_over_them', async ({ page }) => {
  // seen from above, the clip off: tree A's tube halfway down the grid of 80 um. While the view
  // turns (each frame a little: the engine's moving frames, the volume drawn over the tubes
  // resolved into the canvas, a ray a pixel), the tube's pixels keep its colour under the volume
  // before it and the pixels beside it show the volume, as at rest
  await open(
    page,
    '&view=3d&mode=volume&clip=off&cam=640,320,40,-90,89.4,2400',
    'field:ged@0',
    'even.zarr',
  )
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tubes ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0)
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(500)
  const rest = await shot(page)
  // tree A's axis from (0, 0) to (600, 300) um at z = 40 um, its radius 20 um; beside it 60 um
  // off its axis on either side
  const side: [number, number] = [-300 / Math.hypot(600, 300), 600 / Math.hypot(600, 300)]
  const along = [0.3, 0.5, 0.7].map((f) => [600 * f, 300 * f] as const)
  const at = (p: Vec3) =>
    page
      .evaluate((p) => window.voxelEngine?.screenOf(0, p), p)
      .then((xy) => {
        if (!xy) throw new Error(`${String(p)} is behind the eye`)
        return xy
      })
  const tube = await Promise.all(along.map(([x, y]) => at([x, y, 40])))
  const beside = await Promise.all(
    along.flatMap(([x, y]) => [60, -60].map((d) => at([x + d * side[0], y + d * side[1], 40]))),
  )
  // turning: a thousandth of a degree each frame, to and fro (the picture stays where it is)
  await page.evaluate(() => {
    const w = window as unknown as { turning?: { on: boolean; resolved: number[] } }
    const state = { on: true, resolved: [] as number[] }
    w.turning = state
    let k = 0
    const step = () => {
      if (!state.on) return
      window.voxelEngine?.turn(k++ % 2 === 0 ? 0.001 : -0.001)
      state.resolved.push(window.voxelEngine?.stats()?.resolved ?? 0)
      requestAnimationFrame(step)
    }
    requestAnimationFrame(step)
  })
  await page.waitForTimeout(400)
  const moving = await shot(page)
  const resolved = await page.evaluate(() => {
    const w = window as unknown as { turning: { on: boolean; resolved: number[] } }
    w.turning.on = false
    return w.turning.resolved
  })
  // every frame from the second on drew the moving path
  expect(resolved.length).toBeGreaterThan(3)
  expect(resolved.slice(2).every((n) => n === 1)).toBe(true)
  const far = (a: number[], b: number[]) => Math.max(...a.map((v, c) => Math.abs(v - (b[c] ?? 0))))
  for (const [k, xy] of tube.entries()) {
    const still = pixel(rest, xy)
    // the tube shows at rest: not the volume beside it
    expect(far(still, pixel(rest, beside[2 * k] ?? xy))).toBeGreaterThan(40)
    expect(far(pixel(moving, xy), still), `tube at ${String(xy)}`).toBeLessThanOrEqual(12)
  }
  const background = pixel(rest, [1, 1])
  for (const xy of beside) {
    const still = pixel(rest, xy)
    // the volume shows beside the tube at rest: not the background
    expect(far(still, background)).toBeGreaterThan(20)
    expect(far(pixel(moving, xy), still), `beside at ${String(xy)}`).toBeLessThanOrEqual(12)
  }
})

test('the_viewer_shows_a_store_in_a_volume_panel', async ({ page }) => {
  await open(page, '&view=3d&mode=volume')
  await expect(viewer(page)).toHaveAttribute('data-drawn-slice', '3d:z:40:below')
  const resident = await page.evaluate(() => window.voxelEngine?.stats()?.resident ?? 0)
  expect(resident).toBeGreaterThan(0)
  // the volume: pixels of other colours than the background's at the corner
  const png = await shot(page)
  const background = pixel(png, [1, 1])
  let shown = 0
  for (let y = 0; y < png.height; y += 4)
    for (let x = 0; x < png.width; x += 4) {
      const p = pixel(png, [x, y])
      if (Math.max(...p.map((c, k) => Math.abs(c - (background[k] ?? 0)))) > 16) shown++
    }
  expect(shown).toBeGreaterThan(200)
})

test('panels_share_the_time', async ({ page }) => {
  await open(page, '&vars=ged,cells.ged&time=0', 'field:ged@0 cells:ged@0')
  await timeSlider(page).focus()
  await page.keyboard.press('ArrowRight')
  await settled(page, 'field:ged@1 cells:ged@1')
  await expect(page.locator('.time-now')).toHaveText('60 s')
  expect(new URL(page.url()).searchParams.get('time')).toBe('60')
})

test('a_z_slice_is_drawn_as_the_fem_picture_with_y_down', async ({ page }) => {
  await open(page, '&slice=z:45&time=0', 'field:ged@0')
  await expect(viewer(page)).toHaveAttribute('data-drawn-slice', 'z:45')
  await page.getByLabel('Range of ged', { exact: true }).selectOption('fixed')
  await page.getByLabel('Range minimum of ged').fill('0')
  await page.getByLabel('Range maximum of ged').fill('1000')
  await page.getByLabel('Range maximum of ged').press('Enter')
  await expect(viewer(page)).toHaveAttribute('data-drawn-range', '0,1000')
  await settled(page, 'field:ged@0')
  const rect = await page.locator(CANVAS).boundingBox()
  if (!rect) throw new Error('no canvas')
  // the fitted picture of the plane z, as the FEM viewer fits it: y downwards
  const view = new View()
  view.setSize({ width: rect.width, height: rect.height, dpr: 1 })
  view.setBounds(planeBounds(BOX, 2))
  const [left, top] = view.toPx(toPicture([0, 0], 2))
  const [, bottom] = view.toPx(toPicture([0, DIMS[1] * VOXEL_UM], 2))
  const png = await shot(page)
  const viridis = colormaps.viridis
  const step = tableStep(viridis) + 2
  const near = (at: [number, number], v: number) => {
    const got = pixel(png, at)
    const want = sampleColormap(viridis, v / 1000)
    for (let c = 0; c < 3; c++) {
      expect(
        Math.abs((got[c] ?? 0) - (want[c] ?? 0)),
        `${String(v)} at ${at.join(',')}`,
      ).toBeLessThanOrEqual(step)
    }
  }
  // voxel (0, 0, 4) at the top left, (0, 63, 4) at the bottom left
  near([left + 2, top + 2], value(0, 0, 0, 0, 4))
  near([left + 2, bottom - 2], value(0, 0, 0, 63, 4))
})

/**
 * A panel's canvas on the page (the first's by default) and its fitted z slice: the page point of
 * a point of the plane (um), and the plane's point (um) of a page point.
 */
async function fittedZ(page: Page, panel = 0) {
  const canvas = page.locator(CANVAS).nth(panel)
  const rect = await canvas.boundingBox()
  if (!rect) throw new Error('no canvas')
  // the canvas's size in whole CSS px, as the viewer fits the picture to it
  const { width, height } = await canvas.evaluate((c) => ({
    width: c.clientWidth,
    height: c.clientHeight,
  }))
  const view = new View()
  view.setSize({ width, height, dpr: 1 })
  view.setBounds(planeBounds(BOX, 2))
  return {
    rect,
    at: (um: [number, number]): [number, number] => {
      const [x, y] = view.toPx(toPicture(um, 2))
      return [rect.x + x, rect.y + y]
    },
    umAt: ([x, y]: [number, number]): [number, number] =>
      fromPicture(view.toUm([x - rect.x, y - rect.y]), 2),
  }
}

/** The probe's point, um, as it reads (none: it reads no point). */
async function probePoint(page: Page): Promise<number[] | undefined> {
  const where = await page.locator('.probe-where').textContent()
  return /^x (\S+), y (\S+), z (\S+) µm$/
    .exec(where ?? '')
    ?.slice(1)
    .map(Number)
}

test('the_probe_reads_the_stored_value_and_its_level', async ({ page }) => {
  // the plane z = 45 um (voxel centres of z index 4) at t 1
  await open(page, '&slice=z:45&time=60', 'field:ged@1')
  const probe = page.getByRole('region', { name: 'Probe' })
  await expect(probe.locator('.probe-where')).toHaveText('Point at the grid')
  const { rect, at } = await fittedZ(page)
  // the voxel (12, 3, 4) at its centre: (125, 35, 45) um
  await page.mouse.move(...at([125, 35]))
  const row = probe.locator('.probe-cursor[data-layer="field:ged"]')
  await expect(row).toHaveAttribute('data-value', String(value(0, 1, 12, 3, 4)))
  expect(value(0, 1, 12, 3, 4)).toBe(150)
  await expect(row.locator('.probe-value')).toHaveText('150\u00a0mM')
  await expect(row.locator('.probe-level')).toHaveText('level 0')
  // the point, within the pointer's whole pixels of the canvas (closer than 1.58 um)
  const point = await probePoint(page)
  expect(point?.[0]).toBeCloseTo(125, -0.5)
  expect(point?.[1]).toBeCloseTo(35, -0.5)
  expect(point?.[2]).toBe(45)
  // off the grid (beside it on the canvas): no value; the pointer away: none either
  const inside = ([x, y]: [number, number]) =>
    x > rect.x + 2 && x < rect.x + rect.width - 2 && y > rect.y + 2 && y < rect.y + rect.height - 2
  const off = [at([-20, 35]), at([125, -20]), at([1300, 35]), at([125, 660])].find(inside)
  if (!off) throw new Error('the grid fills the canvas')
  await page.mouse.move(...off)
  await expect(row).not.toHaveAttribute('data-value')
  await expect(row.locator('.probe-level')).toHaveCount(0)
  await expect(probe.locator('.probe-where')).toHaveText('Off the grid')
  await page.mouse.move(rect.x + rect.width / 2, rect.y + rect.height + 200)
  await expect(probe.locator('.probe-where')).toHaveText('Point at the grid')
})

test('a_voxel_without_a_value_reads_no_value_at_its_point', async ({ page }) => {
  // ged has no value at level 0 from x 600 to 700 um (a lumen): the probe says so at the point
  await open(
    page,
    '&slice=z:45&time=60&vars=ged,cells.ged',
    'field:ged@1 cells:ged@1',
    'lumen.zarr',
  )
  const { at } = await fittedZ(page)
  await page.mouse.move(...at([645, 35]))
  const ged = page.locator('.probe-cursor[data-layer="field:ged"]')
  const cells = page.locator('.probe-cursor[data-layer="cells:ged"]')
  await expect(cells).toHaveAttribute('data-value', String(value(0, 1, 64, 3, 4)))
  await expect(ged.locator('.probe-value')).toHaveText('no value')
  await expect(ged).not.toHaveAttribute('data-value')
  await expect(ged.locator('.probe-level')).toHaveCount(0)
  await expect(ged).not.toHaveAttribute('data-reading')
  const point = await probePoint(page)
  expect(point?.[0]).toBeCloseTo(645, -0.5)
  expect(point?.[2]).toBe(45)
  // ged alone: still the point, not "Off the grid"
  await page
    .locator('.chip[data-layer="cells:ged"]')
    .getByRole('button', { name: /Remove/ })
    .click()
  await settled(page, 'field:ged@1')
  // one panel now: the canvas's picture is fitted again
  const alone = await fittedZ(page)
  await page.mouse.move(...alone.at([655, 45]))
  await expect(ged.locator('.probe-value')).toHaveText('no value')
  expect((await probePoint(page))?.[0]).toBeCloseTo(655, -0.5)
})

test('the_probe_follows_the_view_under_a_resting_pointer', async ({ page }) => {
  await open(page, '&slice=z:45&time=60', 'field:ged@1')
  const { rect, at, umAt } = await fittedZ(page)
  const canvas = page.locator(CANVAS).first()
  // a wheel over the canvas, the pointer never moved there: the probe reads the point under it
  const a = at([125, 35])
  await canvas.dispatchEvent('wheel', { clientX: a[0], clientY: a[1], deltaY: -200 })
  await expect.poll(() => probePoint(page)).toBeDefined()
  expect((await probePoint(page))?.[0]).toBeCloseTo(125, -0.5)
  await expect(page.locator('.probe-cursor[data-layer="field:ged"]')).toHaveAttribute(
    'data-value',
    String(value(0, 1, 12, 3, 4)),
  )
  // zoomed in, the pointer moved; a double click fits the view: the probe reads the point now
  // under the pointer, of the fitted view
  const b: [number, number] = [rect.x + rect.width * 0.6, rect.y + rect.height * 0.55]
  await page.mouse.move(...b)
  const zoomed = await probePoint(page)
  await page.mouse.dblclick(...b)
  const want = umAt(b)
  await expect.poll(async () => (await probePoint(page))?.[0]).not.toBe(zoomed?.[0])
  const fitted = await probePoint(page)
  expect(fitted?.[0]).toBeCloseTo(want[0], -0.5)
  expect(fitted?.[1]).toBeCloseTo(want[1], -0.5)
  // a drag let go of beyond the canvas: the pointer is away
  await page.mouse.down()
  await page.mouse.move(b[0], rect.y + rect.height + 150, { steps: 4 })
  await page.mouse.up()
  await expect(page.locator('.probe-where')).toHaveText('Point at the grid')
})

test('the_probe_reads_where_the_pointer_rests_after_a_slow_read', async ({ page }) => {
  // the plane z = 45 um at 60 s: x of 125 and 400 um in the first brick of level 0 (x below
  // 640 um), 900 um in the second
  await open(page, '&slice=z:45&time=60', 'field:ged@1')
  const { at } = await fittedZ(page)
  const row = page.locator('.probe-cursor[data-layer="field:ged"]')
  const resting = String(value(0, 1, 12, 3, 4))
  // where the pointer rests read first: its brick is on the host from then on
  await page.mouse.move(...at([125, 35]))
  await expect(row).toHaveAttribute('data-value', resting)
  await page.mouse.move(...at([405, 35]))
  await expect(row).toHaveAttribute('data-value', String(value(0, 1, 40, 3, 4)))
  // every brick read from now on held 1.5 s: the second brick's read is in flight while the
  // pointer moves back to rest, whose value is on the host
  let held = 0
  await page.route(/a\.zarr\/fields\/.*\/c\//, async (route) => {
    held++
    await new Promise((done) => setTimeout(done, 1500))
    await route.continue().catch(() => undefined)
  })
  await page.mouse.move(...at([905, 35]))
  await expect.poll(() => held).toBeGreaterThan(0)
  await page.mouse.move(...at([125, 35]))
  await expect(row).toHaveAttribute('data-value', resting)
  // the slow read ends and leaves the value where the pointer rests
  await page.waitForTimeout(2500)
  await expect(row).toHaveAttribute('data-value', resting)
  await expect(row).not.toHaveAttribute('data-reading')
})

test('a_tap_on_a_touch_screen_reads_the_probe_there', async ({ browser }) => {
  // a phone: no hover, a tap (no move beyond the slop) probes where it lands, and pans nothing
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
  })
  const page = await context.newPage()
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(String(error)))
  try {
    await open(page, '&slice=z:45&time=60', 'field:ged@1')
    const { at } = await fittedZ(page)
    const row = page.locator('.probe-cursor[data-layer="field:ged"]')
    await page.touchscreen.tap(...at([125, 35]))
    await expect(row).toHaveAttribute('data-value', String(value(0, 1, 12, 3, 4)))
    expect((await probePoint(page))?.[1]).toBeCloseTo(35, -0.5)
    // the view did not move: a second tap reads the fitted view's point too
    await page.touchscreen.tap(...at([305, 205]))
    await expect(row).toHaveAttribute('data-value', String(value(0, 1, 30, 20, 4)))
    expect((await probePoint(page))?.[0]).toBeCloseTo(305, -0.5)
  } finally {
    await context.close()
  }
})

test('the_probe_in_3d_reads_the_surface_under_the_pointer', async ({ page }) => {
  // even.zarr's ged is 10 - 0.005 x um at every level and time: its iso-surface at 7 is the plane
  // x = 600 um. The pointer over that plane: the point picked lies on it, the value read there at
  // level 0 within 1 % of 7, no vessel. A new time picks again, the point of that time's surface
  await open(
    page,
    '&view=3d&mode=iso&iso=7&clip=off&cam=640,320,40,-60,35,2500&time=60',
    'field:ged@1',
    'even.zarr',
  )
  await expect.poll(() => page.evaluate(() => window.voxelEngine?.isoShown(0))).toBe(true)
  const canvas = page.locator(CANVAS).first()
  const rect = await canvas.boundingBox()
  if (!rect) throw new Error('no canvas')
  const at = async (p: Vec3): Promise<[number, number]> => {
    const xy = await page.evaluate((p) => window.voxelEngine?.screenOf(0, p), p)
    if (!xy) throw new Error(`${String(p)} is behind the eye`)
    return [rect.x + xy[0], rect.y + xy[1]]
  }
  const probe = page.getByRole('region', { name: 'Probe' })
  const row = probe.locator('.probe-cursor[data-layer="field:ged"]')
  const onSurface = async (): Promise<void> => {
    await expect(row).toHaveAttribute('data-value', /\d/)
    expect(Math.abs(Number(await row.getAttribute('data-value')) - 7)).toBeLessThanOrEqual(0.07)
    await expect(row.locator('.probe-level')).toHaveText('level 0')
    const point = await probePoint(page)
    expect(Math.abs((point?.[0] ?? NaN) - 600)).toBeLessThanOrEqual(VOXEL_UM)
    expect(Math.abs((point?.[1] ?? NaN) - 450)).toBeLessThanOrEqual(VOXEL_UM)
    expect(Math.abs((point?.[2] ?? NaN) - 40)).toBeLessThanOrEqual(VOXEL_UM)
    await expect(probe.locator('.probe-vessel[data-vessel="tree"]')).not.toHaveAttribute(
      'data-value',
    )
    // the iso mode picks no point where a ray enters the grid: no line for it
    await expect(probe.locator('.probe-surface')).toHaveCount(0)
  }
  await page.mouse.move(...(await at([600, 450, 40])))
  await onSurface()
  await expect(probe.locator('.probe-time')).toHaveText('at 60 s')
  await page.evaluate(() => window.voxelEngine?.setTime(2))
  await expect(probe.locator('.probe-time')).toHaveText('at 120 s')
  await onSurface()
  // on the canvas with no surface under the pointer: no point; the iso mode reads a surface only
  await page.mouse.move(rect.x + 4, rect.y + 4)
  await expect(probe.locator('.probe-where')).toHaveText('Point at a surface')
  // the pointer away: no point
  await page.mouse.move(rect.x + rect.width / 2, rect.y + rect.height + 200)
  await expect(probe.locator('.probe-where')).toHaveText('Point at a surface')
  await expect(row).not.toHaveAttribute('data-value')

  // the volume: a tube under the pointer names its tree and radius (tree A's top, halfway along
  // it); elsewhere the point is where the ray enters the grid, on its top face, said so
  await page.getByLabel('3D mode').selectOption('volume')
  await settled(page, 'field:ged@2')
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tubes ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0)
  await page.mouse.move(...(await at([300, 150, 60])))
  const tree = probe.locator('.probe-vessel[data-vessel="tree"]')
  await expect(tree).toHaveAttribute('data-value', 'A')
  await expect(probe.locator('.probe-vessel[data-vessel="radius"]')).toHaveAttribute(
    'data-value',
    '20',
  )
  await expect(probe.locator('.probe-surface')).toHaveText('')
  await page.mouse.move(...(await at([1000, 100, 80])))
  await expect(probe.locator('.probe-surface')).toHaveText('where the ray enters the grid')
  await expect(tree).not.toHaveAttribute('data-value')
  const entry = await probePoint(page)
  expect(entry?.[2]).toBe(80)
  expect(Math.abs((entry?.[0] ?? NaN) - 1000)).toBeLessThanOrEqual(VOXEL_UM)
  expect(Math.abs((entry?.[1] ?? NaN) - 100)).toBeLessThanOrEqual(VOXEL_UM)
  await expect(row).toHaveAttribute('data-value', /\d/)
  // the engine never ran more than one pick at once
  expect(await page.evaluate(() => window.voxelEngine?.stats()?.picks.most)).toBe(1)
})

test('a_resting_pointer_reads_a_tube_once_the_tubes_are_drawn', async ({ page }) => {
  // the vessels' pieces held back: the volume drawn whole without its tubes, the pointer resting
  // where tree A's tube is to be reads where the ray enters the grid. The pieces let through and
  // the tubes drawn, the probe names the tube under it: the pointer never moved
  let release = (): void => undefined
  const held = new Promise<void>((resolve) => {
    release = resolve
  })
  await page.route(/\/even\.zarr\/vessels\/start\/c\//, async (route) => {
    await held
    await route.continue()
  })
  await open(
    page,
    '&view=3d&mode=volume&clip=off&cam=640,320,40,-60,35,2500&time=60',
    'field:ged@1',
    'even.zarr',
  )
  const rect = await page.locator(CANVAS).first().boundingBox()
  if (!rect) throw new Error('no canvas')
  const xy = await page.evaluate(() => window.voxelEngine?.screenOf(0, [300, 150, 60]))
  if (!xy) throw new Error('the tube is behind the eye')
  await page.mouse.move(rect.x + xy[0], rect.y + xy[1])
  const probe = page.getByRole('region', { name: 'Probe' })
  await expect(probe.locator('.probe-surface')).toHaveText('where the ray enters the grid')
  expect(await page.evaluate(() => window.voxelEngine?.stats()?.tubes)).toBe(0)
  release()
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tubes ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0)
  await expect(probe.locator('.probe-vessel[data-vessel="tree"]')).toHaveAttribute(
    'data-value',
    'A',
  )
  await expect(probe.locator('.probe-surface')).toHaveText('')
})

/** The `pins` events of the viewer element from now on, as its host hears them. */
async function hearPins(page: Page): Promise<() => Promise<string[]>> {
  const element = page.locator('voxstrata-viewer')
  await element.evaluate((e) => {
    const heard: string[] = []
    e.addEventListener('pins', (event) => heard.push((event as CustomEvent<[string]>).detail[0]))
    ;(e as HTMLElement & { heard?: string[] }).heard = heard
  })
  return () => element.evaluate((e) => (e as HTMLElement & { heard?: string[] }).heard ?? [])
}

/** The marker of point `n` in panel `panel`. */
const pinMarker = (page: Page, n: number, panel = 0): Locator =>
  page
    .locator('.view-panel')
    .nth(panel)
    .locator(`.pin-marker[data-pin="${String(n)}"]`)

/** The centre of `marker` on the page. */
async function centreOf(marker: Locator): Promise<[number, number]> {
  const box = await marker.boundingBox()
  if (!box) throw new Error('no marker')
  return [box.x + box.width / 2, box.y + box.height / 2]
}

/** Whether a marker is off its slice: hollow, its badge not filled. */
const hollow = (marker: Locator): Promise<string> =>
  marker.locator('.ring').evaluate((ring) => getComputedStyle(ring).fill)

const courseStatus = (page: Page): Locator => page.locator('.course-status[role="status"]')

test('a_click_pins_a_point_in_um', async ({ page }) => {
  await open(page, '&slice=z:45&time=60', 'field:ged@1')
  // the time course is offered, and asks for points
  await expect(page.locator('.course .plot-note')).toHaveText(
    'Click the grid to pin points and plot their values over time.',
  )
  const heard = await hearPins(page)
  const { at } = await fittedZ(page)
  // over the voxel (12, 3, 4) at its centre: the point of the plane z = 45 um there
  await page.mouse.click(...at([125, 35]))
  await expect.poll(heard).toEqual(['125,35,45'])
  await expect(page).toHaveURL(/[?&]pins=125,35,45(&|$)/)
  await expect(page.getByRole('list', { name: 'Pinned points' })).toContainText(
    'x 125.0, y 35.0, z 45.0 µm',
  )
  // its marker where it was clicked, on the slice
  const marker = pinMarker(page, 1)
  await expect(page.locator('.pin-marker')).toHaveCount(1)
  await expect(marker).not.toHaveClass(/\boff\b/)
  const [x, y] = await centreOf(marker)
  expect(x).toBeCloseTo(at([125, 35])[0], 0)
  expect(y).toBeCloseTo(at([125, 35])[1], 0)
  // a second point takes the next number; a click on a marker removes its point
  await page.mouse.click(...at([305, 205]))
  await expect.poll(heard).toEqual(['125,35,45', '125,35,45;305,205,45'])
  await expect(page.locator('.pin-marker')).toHaveCount(2)
  await page.mouse.click(x, y)
  await expect(page.locator('.pin-marker')).toHaveCount(1)
  await expect(pinMarker(page, 2)).toHaveCount(1)
  await expect.poll(heard).toEqual(['125,35,45', '125,35,45;305,205,45', '305,205,45'])
})

test('pins_from_the_url_show_their_markers_on_the_slice', async ({ page }) => {
  await open(
    page,
    '&slice=z:45&time=60&vars=ged,cells.ged&pins=125,35,45;305,205,45',
    'field:ged@1 cells:ged@1',
  )
  await expect(page.locator('.pin-marker')).toHaveCount(4)
  // each panel marks both points where they are on its own canvas
  for (const panel of [0, 1]) {
    const { at } = await fittedZ(page, panel)
    for (const [n, um] of [
      [1, [125, 35]],
      [2, [305, 205]],
    ] as const) {
      const marker = pinMarker(page, n, panel)
      await expect(marker).not.toHaveClass(/\boff\b/)
      const [x, y] = await centreOf(marker)
      expect(x).toBeCloseTo(at([...um])[0], 0)
      expect(y).toBeCloseTo(at([...um])[1], 0)
    }
  }
  // the pointer over a marker highlights its point in every panel and in the list
  await page.mouse.move(...(await centreOf(pinMarker(page, 2))))
  await expect(pinMarker(page, 2, 1)).toHaveClass(/highlighted/)
  await expect(page.locator('.pin-entry[data-pin="2"]')).toHaveClass(/highlighted/)
  // the probe's point elsewhere: the other panel marks it, the panel under the pointer does not
  const first = await fittedZ(page, 0)
  const second = await fittedZ(page, 1)
  await page.mouse.move(...first.at([645, 335]))
  const cursor = page.locator('.view-panel').nth(1).locator('.cursor-marker')
  await expect(cursor).toHaveCount(1)
  await expect(page.locator('.view-panel').nth(0).locator('.cursor-marker')).toHaveCount(0)
  const [cx, cy] = await centreOf(cursor)
  expect(cx).toBeCloseTo(second.at([645, 335])[0], -0.5)
  expect(cy).toBeCloseTo(second.at([645, 335])[1], -0.5)
  // a pan moves the markers with the picture, in both panels
  const before = await centreOf(pinMarker(page, 1, 1))
  await page.mouse.down()
  await page.mouse.move(first.at([645, 335])[0] + 60, first.at([645, 335])[1] + 30, { steps: 5 })
  await page.mouse.up()
  await expect
    .poll(async () => (await centreOf(pinMarker(page, 1, 1)))[0] - before[0])
    .toBeCloseTo(60, 0)
  expect((await centreOf(pinMarker(page, 1, 1)))[1] - before[1]).toBeCloseTo(30, 0)
  // the URL's points were the user's: none told back
  expect(new URL(page.url()).searchParams.get('pins')).toBe('125,35,45;305,205,45')
})

test('a_pin_off_the_slice_is_drawn_hollow', async ({ page }) => {
  await open(page, '&slice=z:45&time=60&pins=125,35,45;305,205,25', 'field:ged@1')
  const { at } = await fittedZ(page)
  const on = pinMarker(page, 1)
  const off = pinMarker(page, 2)
  await expect(on).not.toHaveClass(/\boff\b/)
  // off the plane: where it lies along the slice's axis, hollow
  await expect(off).toHaveClass(/\boff\b/)
  const [x, y] = await centreOf(off)
  expect(x).toBeCloseTo(at([305, 205])[0], 0)
  expect(y).toBeCloseTo(at([305, 205])[1], 0)
  expect(await hollow(off)).toBe('none')
  expect(await hollow(on)).not.toBe('none')
  // the slice moved to the second point: it is on it, the first off
  await page.getByLabel('Slice position, µm').fill('25')
  await page.getByLabel('Slice position, µm').press('Enter')
  await expect(viewer(page)).toHaveAttribute('data-drawn-slice', 'z:25')
  await expect(on).toHaveClass(/\boff\b/)
  await expect(off).not.toHaveClass(/\boff\b/)

  // in the 3D view: a point in the part the clip removes is hollow too (the clip keeps z <= 45)
  await open(
    page,
    '&view=3d&mode=volume&slice=z:45&clip=on&side=below&cam=640,320,40,-60,35,2500&time=60' +
      '&pins=125,35,25;125,35,65',
    'field:ged@1',
  )
  await expect(pinMarker(page, 1)).not.toHaveClass(/\boff\b/)
  await expect(pinMarker(page, 2)).toHaveClass(/\boff\b/)
  const rect = await page.locator(CANVAS).first().boundingBox()
  const xy = await page.evaluate(() => window.voxelEngine?.screenOf(0, [125, 35, 65]))
  if (!rect || !xy) throw new Error('the point is behind the eye')
  const [mx, my] = await centreOf(pinMarker(page, 2))
  expect(mx).toBeCloseTo(rect.x + xy[0], 0)
  expect(my).toBeCloseTo(rect.y + xy[1], 0)
})

test('a_pin_off_the_grid_is_refused_with_a_note', async ({ page }) => {
  // the URL's point beyond the grid (1280 um along x) is dropped, said, and leaves the address
  await open(page, '&slice=z:45&time=60&pins=125,35,45;2000,35,45', 'field:ged@1')
  await expect(page.locator('.pin-marker')).toHaveCount(1)
  await expect(courseStatus(page)).toHaveText('The pinned point is off the grid.')
  await expect(page).toHaveURL(/[?&]pins=125,35,45(&|$)/)
  // a click beside the grid on the canvas pins nothing, and says why
  const heard = await hearPins(page)
  const { rect, at } = await fittedZ(page)
  const inside = ([x, y]: [number, number]) =>
    x > rect.x + 2 && x < rect.x + rect.width - 2 && y > rect.y + 2 && y < rect.y + rect.height - 2
  const beside = [at([-20, 35]), at([125, -20]), at([1300, 35]), at([125, 660])].find(inside)
  if (!beside) throw new Error('the grid fills the canvas')
  await page.mouse.click(...at([305, 205]))
  await expect(page.locator('.pin-marker')).toHaveCount(2)
  await expect(courseStatus(page)).toHaveText('')
  await page.mouse.click(...beside)
  await expect(courseStatus(page)).toHaveText('The pinned point is off the grid.')
  await expect(page.locator('.pin-marker')).toHaveCount(2)
  expect(await heard()).toEqual(['125,35,45;305,205,45'])
})

test('a_pin_s_course_loads_progressively_and_names_its_level', async ({ page }) => {
  // the bricks of ged's later times held back: the course reads the time shown first, and says
  // how far it is
  let release: () => void = () => undefined
  const held = new Promise<void>((resolve) => {
    release = resolve
  })
  await page.route(/\/a\.zarr\/fields\/ged\/0\/c\/[12]\//, async (route) => {
    await held
    await route.continue()
  })
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&slice=z:45&time=0` +
      '&pins=125,35,45',
  )
  await expect(page.locator('.course-loading')).toHaveText(/^Loading 1 of 3 times/, {
    timeout: 30_000,
  })
  // the level is said once the courses are loaded: the note has no room for both
  await expect(page.locator('.course-level')).toHaveCount(0)
  const line = page.locator('.course .lane .line[data-pin="1"]')
  await expect(line).toHaveAttribute('data-values', '50')
  release()
  // voxel (12, 3, 4) of level 0 at every time, and the level said
  await expect(line).toHaveAttribute('data-values', '50,150,250')
  await expect(page.locator('.course-loading')).toHaveCount(0)
  await expect(page.locator('.course-level')).toHaveText('Values from level 0')
  // a second point: the first's line stays whole while the second's loads
  await page.unroute(/\/a\.zarr\/fields\/ged\/0\/c\/[12]\//)
  await settled(page, 'field:ged@0')
  const { at } = await fittedZ(page)
  await page.mouse.click(...at([305, 205]))
  await expect(page.locator('.course .lane .line[data-pin="2"]')).toHaveAttribute(
    'data-values',
    [0, 1, 2].map((t) => String(value(0, t, 30, 20, 4))).join(','),
  )
  await expect(line).toHaveAttribute('data-values', '50,150,250')
})

test('the_courses_say_how_many_times_every_lane_holds', async ({ page }) => {
  // two lanes, ged's t 2 and cells.ged's t 1 held back: t 0 is the one time both hold, of 3
  let release: () => void = () => undefined
  const held = new Promise<void>((resolve) => {
    release = resolve
  })
  const late = /\/a\.zarr\/fields\/(ged\/0\/c\/2|cells\.ged\/0\/c\/1)\//
  await page.route(late, async (route) => {
    await held
    await route.continue()
  })
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&slice=z:45&time=0` +
      '&vars=ged,cells.ged&pins=125,35,45',
  )
  const lane = (key: string) => page.locator(`.course .lane[data-layer="${key}"] .line`)
  await expect(lane('field:ged')).toHaveAttribute('data-values', '50,150', { timeout: 30_000 })
  await expect(lane('cells:ged')).toHaveAttribute('data-values', '50,250')
  await expect(page.locator('.course-loading')).toHaveText(/^Loading 1 of 3 times/)
  release()
  await expect(page.locator('.course-loading')).toHaveCount(0)
  await expect(page.locator('.course-level')).toHaveText('Values from level 0')
})

test('a_course_whose_read_failed_says_so_and_names_no_level', async ({ page }) => {
  // ged's bricks of t 1 fail: the course stops, says what failed, and claims no level
  await page.route(/\/a\.zarr\/fields\/ged\/0\/c\/1\//, (route) =>
    route.fulfill({ status: 500, body: 'no' }),
  )
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&slice=z:45&time=0` +
      '&pins=125,35,45',
  )
  await expect(page.locator('.stage-errors')).toContainText(
    'The time course of ged could not be read:',
    { timeout: 30_000 },
  )
  // the worker's failure said once, its message alone: no "Error: " of its name, nor two
  const said = (await page.locator('.stage-errors').textContent()) ?? ''
  expect(said).not.toContain('Error:')
  expect(said).toMatch(/could not be read: \S.*\.$/)
  await expect(page.locator('.course-loading')).toHaveCount(0)
  await expect(page.locator('.course-level')).toHaveCount(0)
  // the browser logs the failed requests themselves
  errors = errors.filter((e) => !/\b500\b/.test(e))
})

for (const width of [1400, 900]) {
  test(`a_pinned_point_s_coordinates_of_five_digits_show_whole at ${String(width)} px`, async ({
    page,
  }) => {
    // three points of a store far from the origin: each entry of the legend says where it is
    // whole, nothing cut off
    await page.setViewportSize({ width, height: 900 })
    await open(
      page,
      '&time=0&pins=30125,40035,10045;30705,40695,10295;30005,40005,10005',
      'field:ged@0',
      'far.zarr',
    )
    const where = page.locator('.pin-where')
    await expect(where).toHaveText([
      'Point 1: x 30125.0, y 40035.0, z 10045.0 µm',
      'Point 2: x 30705.0, y 40695.0, z 10295.0 µm',
      'Point 3: x 30005.0, y 40005.0, z 10005.0 µm',
    ])
    for (let k = 0; k < 3; k++) {
      const fits = await where
        .nth(k)
        .evaluate((e) => e.scrollWidth <= e.clientWidth && e.scrollHeight <= e.clientHeight)
      expect(fits, `point ${String(k + 1)} at ${String(width)} px`).toBe(true)
    }
  })
}

test('a_plot_drawn_anew_without_the_pointer_reads_no_layout', async ({ page }) => {
  // the courses and the totals grow (each line a plot drawn anew) with no pointer over them: the
  // plots do not read where they lie on the page (a layout read each time)
  await page.addInitScript(() => {
    const w = window as unknown as { plotReads: number }
    w.plotReads = 0
    // an svg's own, over the element's it inherits (which it calls)
    SVGSVGElement.prototype.getBoundingClientRect = function (this: SVGSVGElement) {
      if (this.parentElement?.classList.contains('plot-box')) w.plotReads++
      return Element.prototype.getBoundingClientRect.call(this)
    }
  })
  await open(page, '&slice=z:45&time=0&pins=125,35,45;725,35,45', 'field:ged@0')
  await expect(page.locator('.course .line')).toHaveCount(2, { timeout: 30_000 })
  await expect(page.getByRole('heading', { name: 'Totals over time' })).toBeVisible()
  await expect(page.locator('.course-loading')).toHaveCount(0, { timeout: 30_000 })
  expect(await page.evaluate(() => (window as unknown as { plotReads: number }).plotReads)).toBe(0)
})

test('a_click_in_3d_pins_the_point_under_it_and_a_point_within_hides', async ({ page }) => {
  // the volume seen from above and aside: a click on its top face pins the point where the ray
  // enters the grid; a point halfway down the grid, away from the tubes, lies behind that face,
  // its marker hidden
  await open(
    page,
    '&view=3d&mode=volume&clip=off&cam=640,320,40,-60,35,2500&time=60&pins=900,100,40',
    'field:ged@1',
    'even.zarr',
  )
  const rect = await page.locator(CANVAS).first().boundingBox()
  if (!rect) throw new Error('no canvas')
  const at = async (p: Vec3): Promise<[number, number]> => {
    const xy = await page.evaluate((p) => window.voxelEngine?.screenOf(0, p), p)
    if (!xy) throw new Error(`${String(p)} is behind the eye`)
    return [rect.x + xy[0], rect.y + xy[1]]
  }
  await expect(pinMarker(page, 1)).toHaveClass(/\bbehind\b/)
  const heard = await hearPins(page)
  await page.mouse.click(...(await at([1000, 100, 80])))
  await expect.poll(async () => (await heard()).length).toBe(1)
  const [, second] = (await heard())[0]?.split(';') ?? []
  const point = (second ?? '').split(',').map(Number)
  expect(point[2]).toBe(80)
  expect(Math.abs((point[0] ?? NaN) - 1000)).toBeLessThanOrEqual(VOXEL_UM)
  expect(Math.abs((point[1] ?? NaN) - 100)).toBeLessThanOrEqual(VOXEL_UM)
  // on the face it was clicked on: seen, where it was clicked
  const marker = pinMarker(page, 2)
  await expect(marker).toHaveCount(1)
  await expect(marker).not.toHaveClass(/\bbehind\b/)
  const [x, y] = await centreOf(marker)
  const want = await at(point as Vec3)
  expect(x).toBeCloseTo(want[0], 0)
  expect(y).toBeCloseTo(want[1], 0)
  await expect(pinMarker(page, 1)).toHaveClass(/\bbehind\b/)
  // the engine never ran more than one pick at once, the markers' looks with the probe's
  expect(await page.evaluate(() => window.voxelEngine?.stats()?.picks.most)).toBe(1)
})

test('a_click_between_the_iso_surfaces_asks_for_a_surface', async ({ page }) => {
  // even.zarr's iso-surface at 7 is the plane x = 600 um: a click over the grid's top beyond it
  // meets no surface, and is no point off the grid
  await open(
    page,
    '&view=3d&mode=iso&iso=7&clip=off&cam=640,320,40,-60,35,2500&time=60',
    'field:ged@1',
    'even.zarr',
  )
  await expect.poll(() => page.evaluate(() => window.voxelEngine?.isoShown(0))).toBe(true)
  const rect = await page.locator(CANVAS).first().boundingBox()
  const xy = await page.evaluate(() => window.voxelEngine?.screenOf(0, [1000, 100, 80]))
  if (!rect || !xy) throw new Error('the point is behind the eye')
  await page.mouse.click(rect.x + xy[0], rect.y + xy[1])
  await expect(courseStatus(page)).toHaveText('Click a surface to pin a point.')
  await expect(page.locator('.pin-marker')).toHaveCount(0)
})

test('a_course_of_many_times_has_one_target_for_the_pointer', async ({ page }) => {
  // 120 points in the plot's width: the point nearest the pointer is the one target, with its
  // words; no element per point (thousands, made anew with each line's growth)
  await open(page, '&slice=z:15&time=600&pins=55,45,15', 'field:ged@60', 'many.zarr')
  const line = page.locator('.course .line[data-pin="1"]')
  await expect
    .poll(async () => (await line.getAttribute('data-values'))?.split(',').length)
    .toBe(120)
  await expect(page.locator('.course .point')).toHaveCount(0)
  // the point of the time shown, marked: the pointer on it
  const current = line.locator('.current')
  await expect(current).toHaveAttribute('data-t', '60')
  const box = await current.boundingBox()
  if (!box) throw new Error('no point of the time shown')
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  const target = page.locator('.course .point.target')
  await expect(target).toHaveAttribute('data-t', '60')
  // voxel (5, 4, 1) at t 60
  await expect(target).toHaveAttribute('data-value', String(value(0, 60, 5, 4, 1)))
  await expect(target.locator('title')).toHaveText(/^Point 1, ged at /)
  const entry = page.locator('.pin-entry[data-pin="1"]')
  await expect(entry).toHaveClass(/highlighted/)
  // on the target itself (a pixel on: the line's own point is under it), then off the plot: the
  // highlight ends with the target
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2]
  await page.mouse.move(x + 1, y)
  await expect(entry).toHaveClass(/highlighted/)
  await page.mouse.move(0, 0)
  await expect(target).toHaveCount(0)
  await expect(entry).not.toHaveClass(/highlighted/)
  // the same into the plot's empty margin, away from every point
  const plot = await page.locator('.course .plot-box svg').boundingBox()
  if (!plot) throw new Error('no plot')
  await page.mouse.move(x, y)
  await page.mouse.move(x + 1, y)
  await expect(entry).toHaveClass(/highlighted/)
  await page.mouse.move(plot.x + 2, y)
  await expect(target).toHaveCount(0)
  await expect(entry).not.toHaveClass(/highlighted/)
})

test('a_double_tap_in_3d_keeps_the_highlight_of_a_tapped_marker', async ({ browser }) => {
  // on a touch screen, as the 3D view of a mesh: a tap on a marker highlights it; a double tap
  // elsewhere pins nothing and ends nothing; a single tap elsewhere pins there and ends it
  const context = await browser.newContext({
    viewport: { width: 1400, height: 900 },
    hasTouch: true,
  })
  const page = await context.newPage()
  try {
    await open(
      page,
      '&view=3d&mode=volume&clip=off&cam=640,320,40,-60,35,2500&time=60&pins=1000,100,80',
      'field:ged@1',
      'even.zarr',
    )
    const rect = await page.locator(CANVAS).first().boundingBox()
    if (!rect) throw new Error('no canvas')
    const at = async (p: Vec3): Promise<[number, number]> => {
      const xy = await page.evaluate((p) => window.voxelEngine?.screenOf(0, p), p)
      if (!xy) throw new Error(`${String(p)} is behind the eye`)
      return [rect.x + xy[0], rect.y + xy[1]]
    }
    const entry = page.locator('.pin-entry[data-pin="1"]')
    await expect(pinMarker(page, 1)).not.toHaveClass(/\bbehind\b/)
    await page.touchscreen.tap(...(await at([1000, 100, 80])))
    await expect(entry).toHaveClass(/highlighted/)
    // the double tap sent at once, its taps 100 ms apart by their time stamps: two taps of
    // page.touchscreen each wait for the page, which a frame on SwiftShader under load held past
    // DOUBLE_MS, so that they made two single taps
    const [x, y] = await at([300, 500, 80])
    const cdp = await context.newCDPSession(page)
    const start = Date.now() / 1000
    type Touch = 'touchStart' | 'touchEnd'
    const touch = (type: Touch, s: number, points: { x: number; y: number }[]) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points, timestamp: start + s })
    await Promise.all([
      touch('touchStart', 0, [{ x, y }]),
      touch('touchEnd', 0.02, []),
      touch('touchStart', 0.1, [{ x, y }]),
      touch('touchEnd', 0.12, []),
    ])
    await cdp.detach()
    // past when a single tap's pin would have come, with a margin for its pick
    await page.waitForTimeout(DOUBLE_MS + 300)
    await expect(entry).toHaveClass(/highlighted/)
    await expect(page.locator('.pin-marker')).toHaveCount(1)
    // the double tap fitted the view: where the point is now
    await page.touchscreen.tap(...(await at([300, 500, 80])))
    await expect(page.locator('.pin-marker')).toHaveCount(2)
    await expect(entry).not.toHaveClass(/highlighted/)
  } finally {
    await context.close()
  }
})

test('a_tap_in_another_panel_takes_the_3d_probe_there', async ({ browser }) => {
  // two panels of the volume on a touch screen. The mouse from one panel to the other at once:
  // one pick in flight at a time. A tap in A, then one in B: the probe is B's, where it tapped
  // (each tap pins its point too; cleared, so that the markers' looks pick nothing). B turned by
  // a finger: B picks again at its tap once the turn ends, and A, whose tap is no longer the
  // probe, never picks again. Two panels of SwiftShader's volumes through a dozen pictures:
  // more than a minute on a loaded machine
  test.setTimeout(120_000)
  const context = await browser.newContext({
    viewport: { width: 1400, height: 900 },
    hasTouch: true,
  })
  const page = await context.newPage()
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(String(error)))
  try {
    await open(
      page,
      '&vars=ged,cells.ged&view=3d&mode=volume&clip=off&cam=640,320,40,-60,35,2500&time=60',
      'field:ged@1 cells:ged@1',
      'even.zarr',
    )
    const canvases = page.locator(CANVAS)
    const rects = [await canvases.nth(0).boundingBox(), await canvases.nth(1).boundingBox()]
    const [ra, rb] = rects
    if (!ra || !rb) throw new Error('no canvases')
    /** Where `p` (um) lies in panel `i`'s canvas, CSS px of the canvas. */
    const local = async (i: number, p: number[]): Promise<[number, number]> => {
      const xy = await page.evaluate(([i, p]) => window.voxelEngine?.screenOf(i, p), [
        i,
        p as [number, number, number],
      ] as const)
      if (!xy) throw new Error(`${String(p)} is behind the eye`)
      return xy
    }
    const onPage = async (i: number, p: number[]): Promise<[number, number]> => {
      const r = rects[i]
      const [x, y] = await local(i, p)
      if (!r || x < 0 || y < 0 || x > r.width || y > r.height) throw new Error(`${String(p)} off`)
      return [r.x + x, r.y + y]
    }
    const stats = () => page.evaluate(() => window.voxelEngine?.stats()?.picks)
    // the mouse over A, then over B at once, then away
    await page.mouse.move(...(await onPage(0, [1000, 100, 80])))
    await page.mouse.move(...(await onPage(1, [300, 500, 80])))
    await expect(page.locator('.probe-surface')).toHaveText('where the ray enters the grid')
    await page.mouse.move(ra.x + ra.width / 2, ra.y + ra.height + 200)
    await expect(page.locator('.probe-where')).toHaveText('Point at the grid')
    expect((await stats())?.most).toBe(1)

    /** Whether the probe's point lies under `at` (CSS px of panel `i`'s canvas), to 2 px. */
    const under = async (i: number, at: [number, number]): Promise<boolean> => {
      const point = await probePoint(page)
      if (!point) return false
      const [x, y] = await local(i, point)
      return Math.hypot(x - at[0], y - at[1]) <= 2
    }
    const tapA = await local(0, [1000, 100, 80])
    const tapB = await local(1, [300, 500, 80])
    await page.touchscreen.tap(ra.x + tapA[0], ra.y + tapA[1])
    await expect.poll(() => under(0, tapA)).toBe(true)
    await page.touchscreen.tap(rb.x + tapB[0], rb.y + tapB[1])
    await expect.poll(() => under(1, tapB)).toBe(true)
    await expect(page.locator('.pin-marker')).toHaveCount(4)
    await page.getByRole('button', { name: 'Clear' }).click()
    await expect(page.locator('.pin-marker')).toHaveCount(0)
    await expect.poll(async () => (await stats())?.inFlight).toBe(0)
    await expect.poll(() => under(1, tapB)).toBe(true)
    const before = (await stats())?.run ?? 0
    const held = await probePoint(page)

    // B turned by a finger, 80 px to the right
    const cdp = await context.newCDPSession(page)
    const from = { x: rb.x + rb.width / 2, y: rb.y + rb.height / 2 }
    const steps = 8
    await cdp.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ ...from, id: 0 }],
    })
    for (let k = 1; k <= steps; k++) {
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchMove',
        touchPoints: [{ x: from.x + (80 * k) / steps, y: from.y, id: 0 }],
      })
    }
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
    await cdp.detach()
    // the point under B's tap in the view turned, picked once
    // (the pick waits for the frames of the turned view: on SwiftShader under load 2 to 4 s)
    await expect
      .poll(async () => String(await probePoint(page)), { timeout: 30_000 })
      .not.toBe(String(held))
    await settled(page, 'field:ged@1 cells:ged@1')
    await expect.poll(() => under(1, tapB)).toBe(true)
    expect(((await stats())?.run ?? 0) - before).toBe(1)
    expect((await stats())?.most).toBe(1)
  } finally {
    await context.close()
  }
})

test('fit_view_fits_the_grid', async ({ page }) => {
  // the 2D slice: a pan, then Fit view shows the fitted picture again
  await open(page)
  const fitted = await shot(page)
  const box = await page.locator(CANVAS).boundingBox()
  if (!box) throw new Error('no canvas')
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2 + 30, { steps: 4 })
  await page.mouse.up()
  // (a screenshot of SwiftShader's canvas takes about a second on a loaded machine)
  const same = async () => (await shot(page)).data.equals(fitted.data)
  await expect.poll(same, { timeout: 15_000 }).toBe(false)
  await page.getByRole('button', { name: 'Fit view' }).click()
  await expect.poll(same, { timeout: 15_000 }).toBe(true)

  // the 3D view: a pan, then Fit view goes back to the camera it opened with
  await page.getByRole('radio', { name: '3D view' }).click()
  await settled(page, 'field:ged@2')
  const panels = page.locator('.view-panels')
  await expect(panels).toHaveAttribute('data-cam', /./)
  const opened = await panels.getAttribute('data-cam')
  await page.keyboard.down('Shift')
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2 + 30, { steps: 4 })
  await page.mouse.up()
  await page.keyboard.up('Shift')
  await expect(panels).not.toHaveAttribute('data-cam', opened ?? '')
  await page.getByRole('button', { name: 'Fit view' }).click()
  await expect(panels).toHaveAttribute('data-cam', opened ?? '')
})

test('keys_move_the_view_of_the_focused_canvas', async ({ page }) => {
  // the 2D slice: the arrows pan, + and - zoom about the centre, 0 fits
  await open(page, '&slice=z:45&time=60&pins=125,35,45', 'field:ged@1')
  const canvas = page.locator(CANVAS)
  await expect(canvas).toHaveAttribute('tabindex', '0')
  await expect(canvas).toHaveAttribute(
    'aria-keyshortcuts',
    'ArrowLeft ArrowRight ArrowUp ArrowDown + - Home 0',
  )
  const hint = page.locator(`[id="${(await canvas.getAttribute('aria-describedby')) ?? ''}"]`)
  await expect(hint).toContainText('the arrows pan, + and - zoom, Home or 0 fits')
  const marker = pinMarker(page, 1)
  const fitted = await centreOf(marker)
  const { rect } = await fittedZ(page)
  const { width, height } = await canvas.evaluate((c) => ({
    width: c.clientWidth,
    height: c.clientHeight,
  }))
  const step = Math.round(0.1 * Math.min(width, height))
  const centre: [number, number] = [rect.x + width / 2, rect.y + height / 2]
  await canvas.focus()
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowDown')
  await expect.poll(async () => (await centreOf(marker))[0] - fitted[0]).toBeCloseTo(step, 0)
  expect((await centreOf(marker))[1] - fitted[1]).toBeCloseTo(step, 0)
  expect(await canvas.evaluate((c) => getComputedStyle(c).outlineStyle)).toBe('solid')
  await page.keyboard.press('0')
  await expect.poll(async () => (await centreOf(marker))[0] - fitted[0]).toBeCloseTo(0, 0)
  await page.keyboard.press('+')
  await expect
    .poll(async () => (await centreOf(marker))[0] - centre[0])
    .toBeCloseTo((fitted[0] - centre[0]) * 1.1, 0)
  expect((await centreOf(marker))[1] - centre[1]).toBeCloseTo((fitted[1] - centre[1]) * 1.1, 0)
  await page.keyboard.press('Home')
  await expect.poll(async () => (await centreOf(marker))[0] - fitted[0]).toBeCloseTo(0, 0)

  // the 3D view: the arrows turn, Shift and the arrows pan, + zooms, Home resets
  await page.getByRole('radio', { name: '3D view' }).click()
  await settled(page, 'field:ged@1')
  await expect(canvas).toHaveAttribute('aria-keyshortcuts', /Shift\+ArrowLeft/)
  await expect(hint).toContainText('the arrows turn, Shift and the arrows pan')
  const panels = page.locator('.view-panels')
  await expect(panels).toHaveAttribute('data-cam', /./)
  const cam = async () => ((await panels.getAttribute('data-cam')) ?? '').split(',').map(Number)
  const opened = await cam()
  await canvas.focus()
  await page.keyboard.press('ArrowLeft')
  await expect.poll(async () => (await cam())[3]).not.toBe(opened[3])
  const turned = await cam()
  expect(turned.slice(0, 3)).toEqual(opened.slice(0, 3))
  await page.keyboard.press('Shift+ArrowRight')
  await expect.poll(async () => (await cam()).slice(0, 3)).not.toEqual(turned.slice(0, 3))
  expect((await cam())[3]).toBe(turned[3])
  const panned = await cam()
  await page.keyboard.press('+')
  await expect.poll(async () => (await cam())[5]).not.toBe(panned[5])
  expect((await cam())[5]).toBeCloseTo((panned[5] ?? 0) / 1.1, 0)
  await page.keyboard.press('Home')
  await expect.poll(cam).toEqual(opened)
})

test('the_view_restores_from_the_url_alone', async ({ page }) => {
  const query =
    '&vars=ged,cells.ged&view=3d&mode=iso&cam=640.0,320.0,40.0,-60.0,35.0,2500.0&time=60'
  await open(page, query, 'field:ged@1 cells:ged@1')
  const cam = await page.locator('.view-panels').getAttribute('data-cam')
  expect(cam).toBe('640.0,320.0,40.0,-60.0,35.0,2500.0')
  await expect(page.getByLabel('3D mode')).toHaveValue('iso')
  await page.reload()
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@1 cells:ged@1')
  await expect(page.locator('.view-panels')).toHaveAttribute('data-cam', cam ?? '')
  await expect(page.getByLabel('3D mode')).toHaveValue('iso')
})

/** Panel `panel`'s point of `p` (um) in its canvas, CSS px. */
async function canvasPoint(page: Page, p: Vec3, panel = 0): Promise<[number, number]> {
  const xy = await page.evaluate(({ p, panel }) => window.voxelEngine?.screenOf(panel, p), {
    p,
    panel,
  })
  if (!xy) throw new Error(`${String(p)} is behind the eye`)
  return xy
}

/** The largest difference of the channels of two colours. */
const colourGap = (a: readonly number[], b: readonly number[]): number =>
  Math.max(...a.map((v, c) => Math.abs(v - (b[c] ?? 0))))

/**
 * Whether the border between two voxels at `a` and `b` (um, the points on either side of it nearest
 * it, on the screen across it) is drawn as an edge in `edged`, against `plain` without edges: of
 * the pixels between them, one has the edge colour (style.ts `EDGE_STYLE`) over its colour, the
 * others are the same; `antialiased` (the cutaway's faces): the edge colour's ink over them adds
 * up to one pixel's, within a quarter.
 */
async function edgeBetween(
  page: Page,
  plain: PNG,
  edged: PNG,
  a: Vec3,
  b: Vec3,
  antialiased = false,
): Promise<string> {
  const [p, q] = [await canvasPoint(page, a), await canvasPoint(page, b)]
  const [r, g, bl, alpha] = EDGE_STYLE.colour
  const ink = [r, g, bl].map((c) => 255 * c * alpha)
  const steps = Math.ceil(Math.hypot(q[0] - p[0], q[1] - p[1]))
  const seen = new Set<string>()
  const kinds: string[] = []
  for (let k = 0; k <= steps; k++) {
    const at: [number, number] = [
      Math.round(p[0] + ((q[0] - p[0]) * k) / steps),
      Math.round(p[1] + ((q[1] - p[1]) * k) / steps),
    ]
    if (seen.has(String(at))) continue
    seen.add(String(at))
    const [u, e] = [pixel(plain, at), pixel(edged, at)]
    const over = u.map((c, i) => c * (1 - alpha) + (ink[i] ?? 0))
    kinds.push(
      colourGap(u, e) <= 1
        ? 'same'
        : colourGap(e, over) <= 2
          ? 'edge'
          : `${String(u)}>${String(e)}`,
    )
  }
  const edges = kinds.filter((k) => k === 'edge').length
  if (kinds.every((k) => k === 'same')) return 'none'
  if (antialiased) {
    // the share of the edge colour's ink on each pixel, from its green (the field's colours have
    // green), added up
    let share = 0
    for (const at of [...seen].map((s) => s.split(',').map(Number) as [number, number])) {
      const [u, e] = [pixel(plain, at), pixel(edged, at)]
      share += (1 - e[1] / Math.max(1, u[1])) / alpha
    }
    return Math.abs(share - 1) < 0.25 ? 'edge' : `ink ${share.toFixed(2)}: ${kinds.join(' ')}`
  }
  return edges === 1 && kinds.every((k) => k === 'edge' || k === 'same') ? 'edge' : kinds.join(' ')
}

test('the_edges_switch_draws_the_grid_on_slices_and_cut_faces', async ({ page }) => {
  // a.zarr's voxels of 10 um on the slice z = 45 um, fitted (about 7 px a voxel at level 0): the
  // Edges switch, off at first on a voxel store, draws the borders of the voxels of the level
  // drawn, 1 px wide, the voxels' insides their colours; on the cut face of the cutaway seen from
  // close above the same; seen from far, its voxels under 4 px, none, and the stage says why
  await open(page, '&slice=z:45&time=0', 'field:ged@0')
  const edges = page.getByRole('checkbox', { name: 'Edges' })
  await expect(edges).not.toBeChecked()
  const across = async (plain: PNG, edged: PNG, z: number, antialiased = false) => [
    // the border x = 400 um and y = 300 um
    await edgeBetween(page, plain, edged, [397, 305, z], [403, 305, z], antialiased),
    await edgeBetween(page, plain, edged, [405, 297, z], [405, 303, z], antialiased),
    // a voxel's middle
    await edgeBetween(page, plain, edged, [403, 305, z], [407, 305, z], antialiased),
  ]
  const drawn = async () => {
    await page.waitForTimeout(300)
    return shot(page)
  }
  const plain = await drawn()
  await edges.check()
  expect(await across(plain, await drawn(), 45)).toEqual(['edge', 'edge', 'none'])
  await edges.uncheck()
  expect(await across(plain, await drawn(), 45)).toEqual(['none', 'none', 'none'])
  const note = page.locator('.stage-notice').filter({ hasText: 'edges' })
  const hidden = /^Voxel edges hidden: voxels under 4 px at level \d\.$/
  await expect(note).toHaveCount(0)
  // zoomed out on the slice until its voxels are under 4 px: none, said; said no more once off
  await edges.check()
  const canvas = page.locator(CANVAS).first()
  const box = await canvas.boundingBox()
  if (!box) throw new Error('no canvas')
  await expect
    .poll(
      async () => {
        const [clientX, clientY] = [box.x + box.width / 2, box.y + box.height / 2]
        await canvas.dispatchEvent('wheel', { clientX, clientY, deltaY: 200 })
        return note.count()
      },
      { timeout: 10_000 },
    )
    .toBe(1)
  await expect(note).toHaveText(hidden)
  await edges.uncheck()
  await expect(note).toHaveCount(0)
  // the cutaway seen from 600 um above its cut face, then from 30 000 um
  await open(
    page,
    '&slice=z:45&time=0&view=3d&mode=cutaway&cam=400,300,45,-90,89.4,600',
    'field:ged@0',
  )
  const face = await drawn()
  await edges.check()
  expect(await across(face, await drawn(), 45, true)).toEqual(['edge', 'edge', 'none'])
  await expect(note).toHaveCount(0)
  await open(
    page,
    '&slice=z:45&time=0&view=3d&mode=cutaway&cam=400,300,45,-90,89.4,30000',
    'field:ged@0',
  )
  await edges.check()
  await expect(note).toHaveText(hidden)
  await edges.uncheck()
  await expect(note).toHaveCount(0)
})

/** The pixels of `png` within 3 of colour `rgb` in every channel. */
function pixelsOf(png: PNG, rgb: readonly number[]): number {
  let n = 0
  for (let i = 0; i < png.data.length; i += 4) {
    const c = [png.data[i] ?? 0, png.data[i + 1] ?? 0, png.data[i + 2] ?? 0]
    if (colourGap(c, rgb) <= 3) n++
  }
  return n
}

/** The pixels of `png` at least halfway to colour `rgb` from those of `plain`. */
function inked(png: PNG, plain: PNG, rgb: readonly number[]): number {
  let n = 0
  for (let i = 0; i < png.data.length; i += 4) {
    const c = [png.data[i] ?? 0, png.data[i + 1] ?? 0, png.data[i + 2] ?? 0]
    const u = [plain.data[i] ?? 0, plain.data[i + 1] ?? 0, plain.data[i + 2] ?? 0]
    const far = colourGap(u, rgb)
    if (far > 30 && colourGap(c, rgb) <= far / 2) n++
  }
  return n
}

test('the_tag_filters_list_the_store_s_tags', async ({ page }) => {
  // tagged.zarr's tags portal_wall and central_wall: a check box each in the Lines bar with its
  // swatch (the FEM's names and colours, style.ts `tagColour`), on at first, the shown ones in
  // the legend; their outlines on the slice and on the cutaway's cut face, each in its colour,
  // a border pixel of its block in it; unticked, its outline and its legend entry go
  await open(page, '&slice=z:45&time=0', 'field:ged@0', 'tagged.zarr')
  const [PORTAL, CENTRAL] = [tagColour('portal_wall', TAGGED), tagColour('central_wall', TAGGED)]
  const portal = page.getByRole('checkbox', { name: 'portal wall' })
  const central = page.getByRole('checkbox', { name: 'central wall' })
  await expect(portal).toBeChecked()
  await expect(central).toBeChecked()
  const swatches = page.locator('.control-lines .check:has(input[name^="line-"]) .swatch')
  await expect(swatches).toHaveCount(2)
  expect(
    await swatches.evaluateAll((s) => s.map((e) => getComputedStyle(e).backgroundColor)),
  ).toEqual([PORTAL, CENTRAL].map((c) => `rgb(${c.join(', ')})`))
  const legend = page.getByRole('list', { name: 'Outlines' })
  await expect(legend.getByRole('listitem')).toHaveText(['portal wall', 'central wall'])
  const drawn = async () => {
    await page.waitForTimeout(300)
    return shot(page)
  }
  // the border x = 200 um of the portal block, the border y = 200 um of the central one: the
  // pixel on it
  const onBorder = async (png: PNG, a: Vec3, rgb: readonly number[]) => {
    const [x, y] = await canvasPoint(page, a)
    const near = [-1, 0, 1].flatMap((dx) => [-1, 0, 1].map((dy) => pixel(png, [x + dx, y + dy])))
    return near.some((c) => colourGap(c, rgb) <= 3)
  }
  let png = await drawn()
  expect(pixelsOf(png, PORTAL)).toBeGreaterThan(100)
  expect(pixelsOf(png, CENTRAL)).toBeGreaterThan(100)
  expect(await onBorder(png, [200, 300, 45], PORTAL)).toBe(true)
  expect(await onBorder(png, [900, 200, 45], CENTRAL)).toBe(true)
  // the inside of the portal block its value's colour, as without the tags
  await portal.uncheck()
  await expect(legend.getByRole('listitem')).toHaveText(['central wall'])
  png = await drawn()
  expect(pixelsOf(png, PORTAL)).toBe(0)
  expect(pixelsOf(png, CENTRAL)).toBeGreaterThan(100)
  await central.uncheck()
  await expect(legend).toHaveCount(0)
  const none = await drawn()
  expect(pixelsOf(none, CENTRAL)).toBe(0)
  // the cutaway seen from above its cut face z = 45 um: the outlines on the face
  await open(
    page,
    '&slice=z:45&time=0&view=3d&mode=cutaway&cam=600,300,45,-90,89.4,1600',
    'field:ged@0',
    'tagged.zarr',
  )
  // antialiased there: the pixels a tag's ink moves at least halfway to its colour from the face
  // without outlines
  const both = await drawn()
  await page.getByRole('checkbox', { name: 'central wall' }).uncheck()
  const one = await drawn()
  await page.getByRole('checkbox', { name: 'portal wall' }).uncheck()
  const face = await drawn()
  expect(inked(both, face, PORTAL)).toBeGreaterThan(200)
  expect(inked(both, face, CENTRAL)).toBeGreaterThan(200)
  expect(inked(one, face, PORTAL)).toBeGreaterThan(200)
  expect(inked(one, face, CENTRAL)).toBe(0)
  // the volume draws no outlines: their check boxes say where they are drawn, the legend has none
  await page.getByRole('checkbox', { name: 'portal wall' }).check()
  await expect(legend.getByRole('listitem')).toHaveText(['portal wall'])
  await page.getByLabel('3D mode').selectOption('volume')
  await expect(legend).toHaveCount(0)
  await expect(page.getByRole('checkbox', { name: 'portal wall' })).toBeDisabled()
  await expect(page.locator('.control-lines label', { hasText: 'portal wall' })).toHaveAttribute(
    'title',
    "A voxel store outlines its tags on the 2D slice and the cutaway's faces",
  )
})

test('a_boundary_tag_is_outlined_once_where_the_field_ends', async ({ page }) => {
  // flat.zarr, a 2D lobule's store: its outer cut (`field_cut`, a boundary of the field) is the
  // layer of tissue voxels along the hexagon's border, its top side the row y 50 to 60 um; it is
  // outlined once, on the border y = 50 um where the field ends (as the finite elements draw the
  // cut), not on its side towards the tissue, y = 60 um
  await open(page, '&time=0', 'field:S@0', 'flat.zarr')
  await page.waitForTimeout(300)
  const png = await shot(page)
  const cut = tagColour('field_cut', ['portal_wall', 'central_wall', 'field_cut'])
  const [x, top] = await canvasPoint(page, [555, 20, 5])
  const [, bottom] = await canvasPoint(page, [555, 100, 5])
  const column = Array.from({ length: Math.round(bottom - top) + 1 }, (_, k) =>
    colourGap(pixel(png, [x, top + k]), cut) <= 3 ? 1 : 0,
  )
  const runs = column.filter((on, k) => on === 1 && column[k - 1] !== 1).length
  expect(runs, column.join('')).toBe(1)
  const [, at] = await canvasPoint(page, [555, 50, 5])
  const first = column.indexOf(1) + top
  expect(Math.abs(first + 1 - at), `the line about y = 50 um (${String(at)} px)`).toBeLessThan(2)
})

test('the_walls_are_outlined_alike_on_every_panel', async ({ page }) => {
  // lobule.zarr's boundaries come from its domain, not from the image a panel draws: on `S`, on
  // `pressure` (a value in the veins too), on `tissue_fraction` (0 past the tissue) and on `mri`
  // (a signal past the tissue, none in the veins) the pixels of each tag's colour are the same
  const names = ['portal_wall', 'central_wall', 'field_cut']
  const masks: Record<string, string> = {}
  for (const [vars, drawn] of [
    ['S', 'field:S@0'],
    ['pressure', 'flow:pressure'],
    ['tissue_fraction', 'property:tissue_fraction'],
    ['mri', 'imaging:mri@0'],
  ] as const) {
    await open(page, `&time=0&vars=${vars}`, drawn, 'lobule.zarr')
    await page.waitForTimeout(300)
    const png = await shot(page)
    masks[vars] = names
      .map((name) => {
        const colour = tagColour(name, names)
        const on: number[] = []
        for (let i = 0; i < png.width * png.height; i++) {
          const c = [png.data[4 * i] ?? 0, png.data[4 * i + 1] ?? 0, png.data[4 * i + 2] ?? 0]
          if (colourGap(c, colour) <= 3) on.push(i)
        }
        return `${name} ${String(on.length)}: ${on.join(',')}`
      })
      .join('\n')
  }
  // each tag outlined on S
  for (const counts of (masks.S ?? '').split('\n')) expect(counts).not.toMatch(/ 0:/)
  for (const vars of ['pressure', 'tissue_fraction', 'mri']) expect(masks[vars], vars).toBe(masks.S)
})

test('a_store_without_tags_filters_by_the_vessel_trees', async ({ page }) => {
  // a.zarr has vessel trees and no tags: no tag in the Lines bar; in 3D its filters are the
  // trees, a check box each. The legend lists the trees shown with their swatches where the
  // tubes take those colours (by tree), not where they are coloured by their lumen (each piece of
  // a.zarr has a value), nor where the vessels are not drawn (at an opacity of 0)
  await open(page, '&slice=z:45&time=0', 'field:ged@0')
  await expect(page.locator('.control-lines input[name^="line-"]')).toHaveCount(0)
  await expect(page.getByRole('list', { name: 'Outlines' })).toHaveCount(0)
  await expect(page.getByRole('list', { name: 'Vessel trees' })).toHaveCount(0)
  await page.getByRole('radio', { name: '3D view' }).click()
  const group = page.getByRole('group', { name: 'Vessel trees' })
  await expect(group.getByRole('checkbox')).toHaveCount(4)
  const legend = page.getByRole('list', { name: 'Vessel trees' })
  await settled(page, 'field:ged@0')
  await expect(legend).toHaveCount(0)
  await page.getByLabel('Vessel colour').selectOption('tree')
  const names = ['Arterial', 'Portal', 'Venous', 'Biliary']
  await expect(legend.getByRole('listitem')).toHaveText(names)
  const swatches = await legend
    .locator('.swatch')
    .evaluateAll((s) => s.map((e) => getComputedStyle(e).backgroundColor))
  const boxes = await group
    .locator('.swatch')
    .evaluateAll((s) => s.map((e) => getComputedStyle(e).backgroundColor))
  expect(swatches).toEqual(boxes)
  await group.getByRole('checkbox').first().uncheck()
  await expect(legend.getByRole('listitem')).toHaveText(names.slice(1))
  await page.getByRole('slider', { name: 'Vessels opacity' }).fill('0')
  await expect(legend).toHaveCount(0)
})

test('a_store_with_tags_lists_its_trees_where_its_view_outlines_none', async ({ page }) => {
  // tagged.zarr has tags and vessel trees: in the volume view, which outlines no tag, the legend
  // lists the trees the tubes are coloured by (not an empty list of outlines); in the cutaway,
  // which outlines them, its tags
  await open(page, '&view=3d&mode=volume&vcolour=tree&time=0', 'field:ged@0', 'tagged.zarr')
  const trees = page.getByRole('list', { name: 'Vessel trees' })
  await expect(trees.getByRole('listitem')).toHaveText(['Arterial', 'Portal', 'Venous', 'Biliary'])
  await expect(page.getByRole('list', { name: 'Outlines' })).toHaveCount(0)
  await page.getByLabel('3D mode').selectOption('cutaway')
  await expect(page.getByRole('list', { name: 'Outlines' }).getByRole('listitem')).toHaveText(
    TAGGED.map((t) => t.replace(/_/g, ' ')),
  )
  await expect(trees).toHaveCount(0)
})

test('the_cutaway_of_a_voxel_store_shows_the_faces_the_clip_keeps', async ({ page }) => {
  // the 2D slice z = 45, then the 3D cutaway seen from straight above with the side below z = 45
  // kept: its top is the cut face, unlit, each point the colour the slice has there (away from
  // the tubes); a tube crossing the cut shows its cap there, over the face
  await open(page, '&slice=z:45&time=120', 'field:ged@2')
  const slice = await shot(page)
  const { rect, at } = await fittedZ(page)
  // voxel centres of z = 45 um, away from the trees' tubes (along y = x / 2 at z = 40)
  const points: [number, number][] = [
    [125, 205],
    [905, 105],
    [405, 505],
  ]
  const want = points.map((p) => {
    const [x, y] = at(p)
    return pixel(slice, [x - rect.x, y - rect.y])
  })
  await open(
    page,
    '&slice=z:45&time=120&view=3d&mode=cutaway&cam=640,320,40,-90,89.4,2400',
    'field:ged@2',
  )
  await expect(page.getByLabel('3D mode')).toHaveValue('cutaway')
  await expect(page.getByLabel('3D mode').locator('option')).toHaveText([
    'Cutaway',
    'Iso-surfaces',
    'Volume',
  ])
  await expect(page.locator('.stage-notice')).toHaveCount(0)
  expect(new URL(page.url()).searchParams.get('mode')).toBe('cutaway')
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tubes ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0)
  await settled(page, 'field:ged@2')
  await page.waitForTimeout(300)
  const cut = await shot(page)
  for (const [k, p] of points.entries()) {
    const got = pixel(cut, await canvasPoint(page, [p[0], p[1], 45]))
    expect(colourGap(got, want[k] ?? []), `at ${String(p)}`).toBeLessThanOrEqual(3)
  }
  // tree A's tube crosses the cut at (300, 150): its cap, not the face's colour
  const [x, y] = at([305, 155])
  const face = pixel(slice, [x - rect.x, y - rect.y])
  expect(colourGap(pixel(cut, await canvasPoint(page, [300, 150, 45])), face)).toBeGreaterThan(30)
})

for (const theme of ['light', 'dark'] as const) {
  test(`a_cut_lumen_reads_as_a_lumen_not_as_the_page on the ${theme} theme`, async ({ page }) => {
    // hollow.zarr holds no value of ged at x 600 to 700 um: the cut face z = 45 um seen from
    // above has the lumen's grey there, not the page's background (white on light, black on dark)
    await open(
      page,
      `&slice=z:45&time=0&view=3d&mode=cutaway&cam=640,320,40,-90,89.4,2400&theme=${theme}`,
      'field:ged@0',
      'hollow.zarr',
    )
    await page.waitForTimeout(300)
    const png = await shot(page)
    const lumen = pixel(png, await canvasPoint(page, [655, 505, 45]))
    const page_ = pixel(png, [1, 1])
    expect(colourGap(lumen, [128, 128, 128]), `lumen ${String(lumen)}`).toBeLessThanOrEqual(3)
    expect(colourGap(lumen, page_)).toBeGreaterThan(40)
  })
}

test('vessels_as_lines_show_in_their_cut_lumens', async ({ page }) => {
  // lumens.zarr cut at z = 160 um, 10 um above the vessels' axes, seen from straight above: the
  // vessels drawn as lines lie in their lumens under the cut, and show over the lumen's grey,
  // in their colours (by tree: tree A red; by lumen: the top of the panel's range)
  const look = async (colour: string): Promise<[number, number, number]> => {
    await page.goto(
      `/?result=${encodeURIComponent(`${server.url}lumens.zarr`)}&budget=64&time=0&slice=z:160` +
        `&view=3d&mode=cutaway&cam=400,350,150,-90,89.4,1000&vstyle=lines&vcolour=${colour}`,
    )
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(6)
    await settled(page, 'field:ged@0')
    await page.waitForTimeout(300)
    const png = await shot(page)
    // the pixel of tree A's line nearest its point at x = 525 um: the most unlike the grey
    const at = await canvasPoint(page, [525, 250, 150])
    let best: [number, number, number] = [128, 128, 128]
    for (let dy = -3; dy <= 3; dy++)
      for (let dx = -3; dx <= 3; dx++) {
        const p = pixel(png, [at[0] + dx, at[1] + dy])
        if (colourGap(p, [128, 128, 128]) > colourGap(best, [128, 128, 128])) best = p
      }
    // and the lumen beside the line, the grey of a lumen, not the page
    const beside = pixel(png, await canvasPoint(page, [525, 258, 160]))
    expect(colourGap(beside, [128, 128, 128]), `lumen ${String(beside)}`).toBeLessThanOrEqual(3)
    return best
  }
  const byTree = await look('tree')
  expect(colourGap(byTree, [128, 128, 128]), `line ${String(byTree)}`).toBeGreaterThan(60)
  expect(byTree[0]).toBeGreaterThan(150)
  const byLumen = await look('lumen')
  expect(colourGap(byLumen, [128, 128, 128]), `line ${String(byLumen)}`).toBeGreaterThan(60)
  expect(colourGap(byLumen, byTree)).toBeGreaterThan(60)
})

test('a_cut_lumen_hides_what_lies_under_its_floor', async ({ page }) => {
  // xray.zarr cut at z = 160 um, seen from straight above, its vessels as lines by tree: tree A's
  // line in its cut lumen shows over the lumen's grey; tree V's, which crosses under the lumen 110
  // um deeper in the tissue, shows nowhere, not through the lumen either
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}xray.zarr`)}&budget=64&time=0&slice=z:160` +
      '&view=3d&mode=cutaway&cam=400,350,150,-90,89.4,1000&vstyle=lines&vcolour=tree',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(2)
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(300)
  const png = await shot(page)
  // the trees' colours, their terminals' (gpu3d/tubes.ts `treeColour`)
  const like = (colour: readonly number[] = []) => {
    let n = 0
    for (let i = 0; i < png.width * png.height; i++) {
      const p = [png.data[4 * i] ?? 0, png.data[4 * i + 1] ?? 0, png.data[4 * i + 2] ?? 0]
      if (colourGap(p, [...colour]) <= 40) n++
    }
    return n
  }
  expect(like(TAG_COLOURS.A_terminal), "tree A's line in its lumen").toBeGreaterThan(20)
  expect(like(TAG_COLOURS.V_terminal), "tree V's line under the lumen").toBe(0)
})

test('a_cut_on_a_voxel_border_shows_no_tissue_through_its_lumen', async ({ page }) => {
  // rim.zarr cut at z = 160 um, the voxels' border: the face samples the lumen above the cut, grey,
  // while the box kept begins with tissue; tree A's line in that tissue, 5 um under the cut, is
  // hidden by it, not seen through the grey
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}rim.zarr`)}&budget=64&time=0&slice=z:160` +
      '&view=3d&mode=cutaway&cam=400,350,150,-90,89.4,1000&vstyle=lines&vcolour=tree',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(1)
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(300)
  const png = await shot(page)
  let grey = 0
  let red = 0
  for (let i = 0; i < png.width * png.height; i++) {
    const p = [png.data[4 * i] ?? 0, png.data[4 * i + 1] ?? 0, png.data[4 * i + 2] ?? 0]
    if (colourGap(p, [128, 128, 128]) <= 3) grey++
    // the thin line's red over the grey (no colour of the field is that red)
    if ((p[0] ?? 0) - Math.max(p[1] ?? 0, p[2] ?? 0) > 20) red++
  }
  expect(grey, 'the lumen above the cut').toBeGreaterThan(1000)
  expect(red, "tree A's line under the cut").toBe(0)
})

test('a_lumen_deeper_than_the_march_shows_what_lies_in_it', async ({ page }) => {
  // shaft.zarr cut at z = 5900 um, seen from above, its vessels as lines by tree: the lumen's floor
  // lies 5500 um down, past 256 voxels, found across the chunks the store does not hold in a step
  // each; tree A's line 5300 um down in the lumen shows over its grey (cut short at 256 voxels,
  // the floor would hide it)
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}shaft.zarr`)}&budget=64&time=0&slice=z:5900` +
      '&view=3d&mode=cutaway&cam=320,320,5900,-90,89.4,1500&vstyle=lines&vcolour=tree',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(1)
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(300)
  const png = await shot(page)
  let grey = 0
  let red = 0
  for (let i = 0; i < png.width * png.height; i++) {
    const p = [png.data[4 * i] ?? 0, png.data[4 * i + 1] ?? 0, png.data[4 * i + 2] ?? 0]
    if (colourGap(p, [128, 128, 128]) <= 3) grey++
    if ((p[0] ?? 0) - Math.max(p[1] ?? 0, p[2] ?? 0) > 20) red++
  }
  expect(grey, 'the lumen').toBeGreaterThan(10_000)
  expect(red, "tree A's line in the lumen").toBeGreaterThan(20)
})

test('removing_a_panel_while_its_iso_surfaces_build_reads_nothing_given_back', async ({ page }) => {
  // the GPU's work done told 1 s late while the time steps: the iso-surfaces of the next time
  // are still building when the panel of cells.ged is removed; their counts are not read from
  // its buffers given back (the browser would log their use while destroyed)
  await page.addInitScript(() => {
    const proto = GPUQueue.prototype
    const done = Object.getOwnPropertyDescriptor(proto, 'onSubmittedWorkDone')?.value as (
      this: GPUQueue,
    ) => Promise<undefined>
    proto.onSubmittedWorkDone = function (this: GPUQueue) {
      const held = (window as unknown as { holdWork?: number }).holdWork ?? 0
      const work = done.call(this)
      return held > 0
        ? work.then(
            () =>
              new Promise<undefined>((ok) =>
                setTimeout(() => {
                  ok(undefined)
                }, held),
              ),
          )
        : work
    }
  })
  await open(page, '&vars=ged,cells.ged&view=3d&mode=iso&iso=300&time=0', 'field:ged@0 cells:ged@0')
  await page.evaluate(() => Object.assign(window, { holdWork: 1000 }))
  await timeSlider(page).press('ArrowRight')
  await page.waitForTimeout(250)
  await page
    .locator('.chip[data-layer="cells:ged"]')
    .getByRole('button', { name: /Remove/ })
    .click()
  await page.waitForTimeout(1500)
  await page.evaluate(() => Object.assign(window, { holdWork: 0 }))
  await settled(page, 'field:ged@1')
})

test('the_edges_box_says_why_a_volume_or_iso_view_draws_none', async ({ page }) => {
  // the voxels' edges are drawn on the slice and the cutaway's faces: in the volume and iso views
  // the box is disabled and says so, in the cutaway it is not
  await open(page, '&view=3d&mode=volume&time=0', 'field:ged@0')
  const edges = page.getByRole('checkbox', { name: 'Edges' })
  const why = "A voxel store draws its edges on the 2D slice and the cutaway's faces"
  for (const mode of ['volume', 'iso']) {
    await page.getByLabel('3D mode').selectOption(mode)
    await expect(edges, mode).toBeDisabled()
    await expect(page.locator('label.check', { has: edges })).toHaveAttribute('title', why)
  }
  await page.getByLabel('3D mode').selectOption('cutaway')
  await expect(edges).toBeEnabled()
  await page.getByRole('radio', { name: '2D slice' }).click()
  await expect(edges).toBeEnabled()
})

test('the_pressure_lines_box_says_why_a_volume_or_iso_view_draws_none', async ({ page }) => {
  // the pressure's lines lie on the slice and the cutaway's faces, as the voxels' edges do: in
  // the volume and iso views the box is disabled and says so, in the cutaway it is not
  await open(page, '&view=3d&mode=volume&time=0', 'field:ged@0')
  const lines = page.getByRole('checkbox', { name: 'Pressure lines' })
  const why = "A voxel store draws its pressure lines on the 2D slice and the cutaway's faces"
  for (const mode of ['volume', 'iso']) {
    await page.getByLabel('3D mode').selectOption(mode)
    await expect(lines, mode).toBeDisabled()
    await expect(page.locator('label.check', { has: lines })).toHaveAttribute('title', why)
  }
  await page.getByLabel('3D mode').selectOption('cutaway')
  await expect(lines).toBeEnabled()
  await page.getByRole('radio', { name: '2D slice' }).click()
  await expect(lines).toBeEnabled()
})

test('see_through_lines_in_a_cut_lumen_blend_over_its_grey', async ({ page }) => {
  // lumens.zarr's vessels as lines at half their opacity, in the cut lumen on the light theme:
  // tree A's line half over the lumen's grey, not over the page's white
  const look = async (vop: number, at?: [number, number]) => {
    await page.goto(
      `/?result=${encodeURIComponent(`${server.url}lumens.zarr`)}&budget=64&time=0&slice=z:160` +
        '&view=3d&mode=cutaway&cam=400,350,150,-90,89.4,1000&vstyle=lines&vcolour=tree' +
        `&vop=${String(vop)}&theme=light`,
    )
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(6)
    await settled(page, 'field:ged@0')
    await page.waitForTimeout(300)
    const png = await shot(page)
    if (at) return { at, colour: pixel(png, at) }
    // the pixel of tree A's line nearest its point at x = 525 um: the reddest
    const near = await canvasPoint(page, [525, 250, 150])
    let best: [number, number] = near
    for (let dy = -3; dy <= 3; dy++)
      for (let dx = -3; dx <= 3; dx++) {
        const q: [number, number] = [near[0] + dx, near[1] + dy]
        if (pixel(png, q)[0] - pixel(png, q)[1] > pixel(png, best)[0] - pixel(png, best)[1]) {
          best = q
        }
      }
    return { at: best, colour: pixel(png, best) }
  }
  const opaque = await look(1)
  expect(opaque.colour[0], `line ${String(opaque.colour)}`).toBeGreaterThan(150)
  const half = await look(0.5, opaque.at)
  const over = opaque.colour.map((c) => (c + 128) / 2)
  expect(colourGap(half.colour, over), `line ${String(half.colour)}`).toBeLessThanOrEqual(12)
})

test('pressure_lines_show_in_a_cut_lumen_where_the_pressure_has_values', async ({ page }) => {
  // lumens.zarr's ged holds no value in the vessels' lumens, its pressure does (400 + x Pa): cut at
  // z = 160 um and seen from above, the trees hidden, the pressure lines cross tree A's cut lumen
  // over its grey
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}lumens.zarr`)}&budget=64&time=0&slice=z:160` +
      '&view=3d&mode=cutaway&cam=400,350,150,-90,89.4,1000&trees=none&plines=1&theme=light',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(300)
  const png = await shot(page)
  // the lumen: grey, and the lines' white core crossing it
  const [a, b] = [
    await canvasPoint(page, [300, 245, 160]),
    await canvasPoint(page, [700, 255, 160]),
  ]
  let grey = 0
  let white = 0
  for (let y = Math.min(a[1], b[1]); y <= Math.max(a[1], b[1]); y++)
    for (let x = Math.min(a[0], b[0]); x <= Math.max(a[0], b[0]); x++) {
      const p = pixel(png, [x, y])
      if (colourGap(p, [128, 128, 128]) <= 3) grey++
      if (Math.min(...p) > 200) white++
    }
  expect(grey, 'the lumen').toBeGreaterThan(200)
  expect(white, "the lines' core in the lumen").toBeGreaterThan(10)
})

test('the_cutaway_cuts_the_volume_before_the_slice_plane', async ({ page }) => {
  // the plane z = 40 um, the side above kept: the box from z = 40 up, in each 3D mode; the clip
  // off keeps the whole grid
  await open(page, '&slice=z:40&time=0&view=3d&mode=volume&side=above', 'field:ged@0')
  const clip = () => page.evaluate(() => window.voxelEngine?.clipOf(0))
  expect(await clip()).toEqual({ min: [0, 0, 40], max: [1280, 640, 80] })
  for (const mode of ['cutaway', 'iso']) {
    await page.getByLabel('3D mode').selectOption(mode)
    expect(await clip()).toEqual({ min: [0, 0, 40], max: [1280, 640, 80] })
  }
  await page.getByRole('checkbox', { name: 'Clip' }).uncheck()
  expect(await clip()).toBeUndefined()
})

test('the_slice_bar_moves_the_cut_of_a_volume', async ({ page }) => {
  // the volume's cut follows the slice bar: across x, at 600 um, the side above kept
  await open(page, '&time=0&view=3d&mode=volume&side=above', 'field:ged@0')
  await page.getByRole('radio', { name: 'x', exact: true }).click()
  const field = page.getByLabel('Slice position, µm')
  await field.fill('600')
  await field.press('Enter')
  await expect(page).toHaveURL(/[?&]slice=x:600(&|$)/)
  expect(await page.evaluate(() => window.voxelEngine?.clipOf(0))).toEqual({
    min: [600, 0, 0],
    max: [1280, 640, 80],
  })
})

// the Lines bar of a voxel store: the pressure lines and the flow on a slice, the vessel trees in
// 3D

/** The straight vessels of tubes.zarr: their axis's y (um), their radius (um). */
const TUBES = [
  { y: 250, radius: 20 },
  { y: 450, radius: 10 },
] as const

/**
 * Opens `store` (tubes.zarr) in the 3D view's `mode` seen from straight above its plane z = 150
 * um, the clip off, `query` beside; ged's colours pinned far above its values (Fixed, 1e6 to 2e6),
 * so that its volume is clear and its iso-surfaces none.
 */
async function openTubes(
  page: Page,
  mode: 'volume' | 'iso' | 'cutaway',
  query = '',
  store = 'tubes.zarr',
): Promise<void> {
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}${store}`)}&budget=64&time=0&slice=z:150` +
      `&view=3d&mode=${mode}&clip=off&cam=400,350,150,-90,89.4,1000${query}`,
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await page.getByLabel('Range of ged', { exact: true }).selectOption('fixed')
  await page.getByLabel('Range minimum of ged').fill('1000000')
  await page.getByLabel('Range maximum of ged').fill('2000000')
  await page.getByLabel('Range maximum of ged').press('Enter')
  // the first picture of a 3D view, as long as `settled`'s is given: SwiftShader compiles the
  // pipelines of the tubes and of the volume over them before it
  await expect(viewer(page)).toHaveAttribute('data-drawn-range', /^1000000,2000000/, {
    timeout: 30_000,
  })
}

/** The engine's stats. */
const engineStats = (page: Page) => page.evaluate(() => window.voxelEngine?.stats())

/** Waits until the first panel draws `tubes` tubes, and has drawn them with nothing loading. */
async function tubesDrawn(page: Page, tubes: number): Promise<void> {
  await expect.poll(async () => (await engineStats(page))?.tubes, { timeout: 30_000 }).toBe(tubes)
  const frames = (await engineStats(page))?.frames ?? 0
  await expect
    .poll(
      async () => {
        const s = await engineStats(page)
        return (s?.frames ?? 0) > frames && s?.loading === 0
      },
      { timeout: 30_000 },
    )
    .toBe(true)
}

/**
 * The width (px) of the tube across the line on the screen from `a` to `b` (um, both beside it),
 * and that line's px per um: the pixels whose colour lies nearer the tube's middle than the
 * background's, sampled at a quarter of a px.
 */
async function widthAcross(
  page: Page,
  png: PNG,
  a: Vec3,
  b: Vec3,
): Promise<{ px: number; pxPerUm: number; middle: [number, number, number] }> {
  const [p, q] = [await canvasPoint(page, a), await canvasPoint(page, b)]
  const length = Math.hypot(q[0] - p[0], q[1] - p[1])
  const at = (t: number): [number, number] => [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]
  const background = pixel(png, at(0))
  const middle = pixel(png, at(0.5))
  const contrast = colourDistance(middle, background)
  expect(contrast).toBeGreaterThan(60)
  const n = Math.ceil(length * 4)
  let inside = 0
  for (let k = 0; k <= n; k++) {
    if (colourDistance(pixel(png, at(k / n)), background) > contrast / 2) inside++
  }
  return {
    px: (inside / (n + 1)) * length,
    pxPerUm: length / Math.hypot(...b.map((v, i) => v - (a[i] ?? 0))),
    middle,
  }
}

const colourDistance = (a: number[], b: number[]) =>
  Math.hypot((a[0] ?? 0) - (b[0] ?? 0), (a[1] ?? 0) - (b[1] ?? 0), (a[2] ?? 0) - (b[2] ?? 0))

/** The largest difference from `background` of the pixels within `r` px of `p`. */
function mostDifferent(png: PNG, p: [number, number], background: number[], r: number): number {
  let most = 0
  for (let dy = -r; dy <= r; dy++)
    for (let dx = -r; dx <= r; dx++) {
      most = Math.max(most, colourGap(pixel(png, [p[0] + dx, p[1] + dy]), background))
    }
  return most
}

test('pressure_lines_are_drawn_on_a_slice', async ({ page }) => {
  // the pressure's iso-lines over ged's slice: switched on by the URL, its bricks resident, the
  // legend's step of the lines; switched off in the Lines bar, the URL says so
  await open(page, '&plines=1&time=0', 'field:ged@0')
  const lines = page.getByRole('checkbox', { name: 'Pressure lines' })
  await expect(lines).toBeChecked()
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.residentImages() ?? []))
    .toContain('pressure')
  // pressure 400 + x over x of 0 to 127 voxels: round levels 10 Pa apart
  await expect(page.locator('.flow-legend .pressure-lines')).toHaveAttribute('data-step', '10')
  await lines.uncheck()
  await expect(page).toHaveURL(/[?&]plines=0(&|$)/)
  await expect(page.locator('.flow-legend')).toHaveCount(0)
})

test('pressure_lines_are_drawn_on_the_cutaway_s_faces', async ({ page }) => {
  // the cut face z = 45 um seen from straight above: pressure 400 + x (x the voxel's index, of
  // 10 um) has its level 410 at x = 105 um, drawn white over the face's colour; 50 um beside it
  // the face is as without the lines
  await open(
    page,
    '&slice=z:45&time=0&view=3d&mode=cutaway&cam=640,320,40,-90,89.4,2400',
    'field:ged@0',
  )
  await page.waitForTimeout(300)
  const plain = await shot(page)
  await page.getByRole('checkbox', { name: 'Pressure lines' }).check()
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.residentImages() ?? []))
    .toContain('pressure')
  await settled(page, 'field:ged@0')
  await page.waitForTimeout(300)
  const lined = await shot(page)
  const on = await canvasPoint(page, [105, 205, 45])
  const off = await canvasPoint(page, [155, 205, 45])
  expect(colourGap(pixel(lined, on), pixel(plain, on))).toBeGreaterThan(40)
  expect(colourGap(pixel(lined, off), pixel(plain, off))).toBeLessThanOrEqual(3)
  await expect(page.locator('.flow-legend .pressure-lines')).toHaveAttribute('data-step', '10')
})

test('flow_lines_and_arrows_are_drawn_from_the_store_s_velocity', async ({ page }) => {
  // 16 x 16 seeds on the plane, lines traced through the velocity's bricks once they arrived; the
  // arrows on the slice; the legend of the speed beside them
  await open(page, '&arrows=1&flines=1&time=0', 'field:ged@0')
  await expect
    .poll(async () => (await engineStats(page))?.flow?.vertices ?? 0, { timeout: 30_000 })
    .toBeGreaterThan(0)
  await expect(page.getByRole('checkbox', { name: 'Flow lines' })).toBeChecked()
  await expect(page.getByRole('checkbox', { name: 'Flow arrows' })).toBeChecked()
  const legend = page.getByRole('region', { name: 'Legend of the flow speed' })
  await expect(legend).toContainText('Flow lines and arrows')
  // the speed's range from the velocity's components: |(3, 1, 0.5)| um/s down three decades
  await expect(legend).toHaveAttribute('data-hi', String(Math.hypot(3, 1, 0.5)))
  await expect(legend).toContainText(/Arrows one every \d+/)
  // the speed's colours of a mesh's arrows (magma from 0.4): its slowest purple red
  // (140, 41, 129), not near black
  const ends = await legend.locator('canvas').evaluate((canvas: HTMLCanvasElement) => {
    const data = canvas.getContext('2d')?.getImageData(0, 0, canvas.width, 1).data ?? []
    return [[...data.slice(0, 3)], [...data.slice(-4, -1)]]
  })
  const slowest = sampleColormap(colormaps.magma, 0.4).map(Math.round)
  expect(colourGap(ends[0] ?? [], slowest)).toBeLessThanOrEqual(1)
  expect(Math.max(...(ends[0] ?? []))).toBeGreaterThan(120)
  await expect(page.locator('.stage-notice', { hasText: 'perfusion' })).toHaveCount(0)
  // the flow lines off in the Lines bar: the URL says so (`0`, as `plines`), the arrows stay
  await page.getByRole('checkbox', { name: 'Flow lines' }).uncheck()
  await expect(page).toHaveURL(/[?&]flines=0(&|$)/)
  await expect(legend).toContainText('Flow arrows')
})

test('pressure_lines_and_flow_on_one_slice_draw_both', async ({ page }) => {
  await open(page, '&plines=1&flines=1&time=0', 'field:ged@0')
  await expect
    .poll(async () => (await engineStats(page))?.flow?.vertices ?? 0, { timeout: 30_000 })
    .toBeGreaterThan(0)
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.residentImages() ?? []))
    .toContain('pressure')
  await expect(page.getByRole('region', { name: 'Legend of the flow speed' })).toContainText(
    'Flow lines',
  )
  await expect(page.locator('.flow-legend .pressure-lines')).toHaveCount(1)
})

test('a_store_without_velocities_turns_flow_off_with_a_note', async ({ page }) => {
  // a run before the velocities were stored: its pressure lines as ever, no
  // flow controls, a note of the flow the URL asked for, nothing traced
  await open(page, '&plines=1&time=0', 'field:ged@0', 'still.zarr')
  await expect(page.getByRole('checkbox', { name: 'Pressure lines' })).toBeChecked()
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.residentImages() ?? []))
    .toContain('pressure')
  for (const name of ['Flow arrows', 'Flow lines']) {
    await expect(page.getByRole('checkbox', { name })).toHaveCount(0)
  }
  await expect(page.locator('.stage-notice')).toHaveCount(0)
  // the host asks for the flow later: said then, the pressure not said to be missing
  await page.evaluate(() => {
    const element = document.querySelector('voxstrata-viewer')
    element?.setAttribute('arrows', '1')
    element?.setAttribute('flines', '1')
  })
  const said = page.locator('.stage-notice', { hasText: 'holds no velocity' })
  await expect(said).toHaveCount(1)
  await expect(said).not.toContainText('pressure')
  expect((await engineStats(page))?.flow).toBeUndefined()
})

test('one_panel_s_flow_leaves_another_panel_s_image_its_bricks', async ({ page }) => {
  // an atlas of 16 MiB, fewer bricks than both slices and the flow's velocity want: the flow's
  // bricks come after the other panel's image, so mri keeps every brick it wants, and the flow
  // of ged is drawn (at a coarser level whole) and said to be held in part
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}gap.zarr`)}&budget=16` +
      '&vars=mri,ged&flines=;1&time=0&slice=z:150',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect
    .poll(async () => (await engineStats(page))?.flow?.vertices ?? 0, { timeout: 30_000 })
    .toBeGreaterThan(0)
  await settled(page, 'imaging:mri@0 field:ged@0')
  expect(await page.evaluate(() => window.voxelEngine?.cutOf(0))).toBe(0)
  await expect(page.locator('.stage-notice', { hasText: 'the flow' })).toContainText('ged')
})

test('the_flow_and_the_lines_keep_their_bricks_when_the_panels_fill_the_budget', async ({
  page,
}) => {
  // an atlas of 16 MiB, fewer bricks than the panels' images and the flow's velocity want together
  // (as at 100 um with 256 MiB): the flow's bricks and the lines' before the images' finest, so
  // the flow is drawn (at the finest level whole) and the lines too; the panels say what of
  // their pictures is left out
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}gap.zarr`)}&budget=16` +
      '&vars=ged,mri,early,cells.ged&plines=1&flines=1;;;&arrows=1&time=0&slice=z:150',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect
    .poll(async () => (await engineStats(page))?.flow?.vertices ?? 0, { timeout: 30_000 })
    .toBeGreaterThan(0)
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.residentImages() ?? []))
    .toContain('pressure')
  await expect(page.locator('.stage-notice', { hasText: 'budget' }).first()).toBeVisible()
})

test('the_cutaway_keeps_its_image_s_bricks_before_the_mask_s_under_the_budget', async ({
  page,
}) => {
  // the cutaway of a store whose domain covers every voxel (a mask brick for every face brick)
  // with lumens and a bead: the mask's coarsest level ranks with the image, its finer levels
  // below it. In an atlas that holds the image's bricks and the mask's coarsest only, the image
  // keeps every brick of its level (no "drawn from level" note), the mask its coarsest level
  // (the outlines and the lumens drawn coarser, said so); under any budget no finer mask brick is
  // held while one of the image's is left out
  const query = '&view=3d&mode=cutaway&time=0&slice=z:45'
  const bricksAt = async (store: string, budget: number) => {
    await page.goto(
      `/?result=${encodeURIComponent(`${server.url}${store}`)}&budget=${String(budget)}${query}`,
    )
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await settled(page, 'field:ged@0')
    return page.evaluate(() => window.voxelEngine?.wantedOf(0) ?? [])
  }
  const whole = await bricksAt('domained.zarr', 256)
  const own = whole.filter((b) => b.image === 'ged').length
  const masks = whole.filter((b) => b.image === '#mask')
  const coarsest = Math.max(...masks.map((b) => b.level))
  const base = masks.filter((b) => b.level === coarsest).length
  expect(own).toBeGreaterThan(0)
  expect(masks.length).toBeGreaterThan(base)
  // the atlas keeps 0.9 of its slots of 1 MiB: room for the image's bricks and the mask's
  // coarsest, not the mask's finer ones too
  const budget = Math.ceil((own + base) / 0.9)
  expect(Math.floor(0.9 * budget)).toBeLessThan(own + masks.length)
  const tight = await bricksAt('domained.zarr', budget)
  const count = (image: string, s: string, level?: number) =>
    tight.filter((b) => b.image === image && b.state === s && (level ?? b.level) === b.level).length
  expect(count('ged', 'cut'), 'the image left out').toBe(0)
  expect(count('#mask', 'cut', coarsest), "the mask's coarsest level left out").toBe(0)
  expect(count('#mask', 'cut'), 'the mask left out').toBeGreaterThan(0)
  await expect(page.locator('.stage-notice', { hasText: /drawn from level/i })).toHaveCount(0)
  await expect(
    page.locator('.stage-notice', {
      hasText: 'the tag outlines and the lumens only in part, drawn coarser',
    }),
  ).toHaveCount(1)
  for (const budget of [2, 3, 4]) {
    const bricks = await bricksAt('domained.zarr', budget)
    const imageCut = bricks.some((b) => b.image === 'ged' && b.state === 'cut')
    const finerHeld = bricks.some(
      (b) => b.image === '#mask' && b.level < coarsest && b.state === 'held',
    )
    expect(imageCut && finerHeld, `${String(budget)} MiB: the mask held before the image`).toBe(
      false,
    )
  }
  // a store of no lumen and no tag (a bath's): the cutaway wants no mask, its note names none
  const lumenless = await bricksAt('lumenless.zarr', 256)
  expect(lumenless.filter((b) => b.image === '#mask')).toHaveLength(0)
})

test('the_tag_outlines_stay_drawn_when_the_budget_holds_the_image_alone', async ({ page }) => {
  // the 2D slice of the bead's store in an atlas with room for the image's bricks alone: the
  // mask's coarsest level ranks with the image and is held all the same (a few of the image's
  // finest bricks give way), so the outline is drawn, from that level, and the note does not
  // say that some of it is missing
  const query = '&time=0&slice=z:45'
  const bricksAt = async (budget: number) => {
    await page.goto(
      `/?result=${encodeURIComponent(`${server.url}domained.zarr`)}&budget=${String(budget)}${query}`,
    )
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await settled(page, 'field:ged@0')
    return page.evaluate(() => window.voxelEngine?.wantedOf(0) ?? [])
  }
  const whole = await bricksAt(256)
  const masks = whole.filter((b) => b.image === '#mask')
  const coarsest = Math.max(...masks.map((b) => b.level))
  const own = whole.filter((b) => b.image === 'ged').length
  const base = masks.filter((b) => b.level === coarsest).length
  const budget = Math.ceil(own / 0.9)
  expect(Math.floor(0.9 * budget)).toBeLessThan(own + base)
  const tight = await bricksAt(budget)
  const held = tight.filter((b) => b.image === '#mask' && b.level === coarsest)
  expect(held.length).toBe(base)
  expect(held.every((b) => b.state === 'held' || b.state === 'absent')).toBe(true)
  const png = await shot(page)
  // the bead's outline in its colour somewhere on the slice
  const [r, g, b] = tagColour('bead', ['bead'])
  let inked = 0
  for (let i = 0; i < png.width * png.height; i++) {
    const near =
      Math.abs((png.data[4 * i] ?? 0) - r) <= 6 &&
      Math.abs((png.data[4 * i + 1] ?? 0) - g) <= 6 &&
      Math.abs((png.data[4 * i + 2] ?? 0) - b) <= 6
    if (near) inked++
  }
  expect(inked, 'pixels of the outline').toBeGreaterThan(20)
  await expect(page.locator('.stage-notice', { hasText: 'not drawn in places' })).toHaveCount(0)
})

test('the_note_says_the_mask_is_not_drawn_in_places_where_its_coarsest_level_is_left_out', async ({
  page,
}) => {
  // the bead's store on the 2D slice (the tag outlines alone) and in the cutaway (the tag
  // outlines and the lumens) in atlases of 1 to 4 MiB: where a brick of the mask's coarsest level
  // is left out the note says the mask's lines are not drawn in places, alike of one and of
  // several, where only finer ones are, that they are drawn coarser
  const seen = new Set<string>()
  for (const [mode, named] of [
    ['', 'the tag outlines'],
    ['&view=3d&mode=cutaway', 'the tag outlines and the lumens'],
  ] as const) {
    for (const budget of [1, 2, 3, 4]) {
      await page.goto(
        `/?result=${encodeURIComponent(`${server.url}domained.zarr`)}&budget=${String(budget)}` +
          `&time=0&slice=z:45${mode}`,
      )
      await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
      await settled(page, 'field:ged@0')
      const bricks = await page.evaluate(() => window.voxelEngine?.wantedOf(0) ?? [])
      const masks = bricks.filter((b) => b.image === '#mask')
      const coarsest = Math.max(...masks.map((b) => b.level))
      const cut = masks.filter((b) => b.state === 'cut')
      const how = cut.some((b) => b.level === coarsest)
        ? 'not drawn in places'
        : cut.length > 0
          ? 'drawn coarser'
          : undefined
      const said = `the GPU budget holds ${named} only in part, ${how ?? ''}`
      await expect(
        page.locator('.stage-notice', { hasText: new RegExp(`${named} only in part`, 'i') }),
        `${mode || 'slice'} at ${String(budget)} MiB`,
      ).toHaveCount(how === undefined ? 0 : 1)
      if (how !== undefined) {
        await expect(
          page.locator('.stage-notice', { hasText: new RegExp(said, 'i') }),
          `${mode || 'slice'} at ${String(budget)} MiB`,
        ).toHaveCount(1)
        seen.add(`${named}: ${how}`)
      }
    }
  }
  // the branch of a coarsest level left out reached, of one and of several
  expect(seen).toContain('the tag outlines: not drawn in places')
  expect(seen).toContain('the tag outlines and the lumens: not drawn in places')
})

test('the_lines_of_a_panel_s_own_image_are_not_said_to_be_held_in_part', async ({ page }) => {
  // a slice of pressure with the pressure's lines, in an atlas of 2 MiB: its own bricks left out
  // are its image's, said with its level; the lines are not said to be held in part
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}gap.zarr`)}&budget=2` +
      '&vars=pressure&plines=1&time=0&slice=z:150',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'flow:pressure')
  expect(await page.evaluate(() => window.voxelEngine?.cutOf(0))).toBeGreaterThan(0)
  await expect(page.locator('.stage-notice', { hasText: /drawn from level/i })).toHaveCount(1)
  await expect(page.locator('.stage-notice', { hasText: 'the lines' })).toHaveCount(0)
})

test('a_panel_says_the_level_it_is_drawn_from_and_a_time_its_image_is_not_written_at', async ({
  page,
}) => {
  // deep.zarr held in part: the level its picture is drawn from, beside the budget's sentence
  await openDeep(page)
  await expect(page.locator('.stage-notice', { hasText: HELD_IN_PART })).toHaveCount(1)
  await expect(
    page.locator('.stage-notice', { hasText: /drawn from level 0 where the budget holds it/i }),
  ).toHaveCount(1)
  // `early` is written at the first time alone (`voxel-app.spec.ts`'s flow.zarr): at the second
  // its panel says so, and draws nothing of it
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}gap.zarr`)}&budget=64&vars=early,ged&time=60`,
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect(page.locator('.stage-notice', { hasText: /not written at this time/i })).toHaveText(
    'early: Not written at this time.',
  )
})

test('the_vessels_are_drawn_coloured_by_the_lumen_concentration', async ({ page }) => {
  // the 3D view's tubes, as the Lines bar has them by default: tubes, by the lumen; they join
  // the picture after its first frame
  await open(page, '&view=3d&mode=volume&clip=off&time=0', 'field:ged@0')
  await expect.poll(async () => (await engineStats(page))?.vessels, { timeout: 30_000 }).toBe(2)
  await expect(page.getByLabel('Vessel style', { exact: true })).toHaveValue('tubes')
  await expect(page.getByLabel('Vessel colour', { exact: true })).toHaveValue('lumen')
})

for (const mode of ['volume', 'iso'] as const) {
  test(`the_vessels_are_tubes_of_their_radius in the ${mode} view`, async ({ page }) => {
    await openTubes(page, mode)
    await tubesDrawn(page, 2)
    await page.waitForTimeout(300)
    const png = await shot(page)
    // across the middle of each vessel's second piece
    for (const { y, radius } of TUBES) {
      const beside = 3 * radius
      const { px, pxPerUm, middle } = await widthAcross(
        page,
        png,
        [525, y - beside, 150],
        [525, y + beside, 150],
      )
      expect(pxPerUm).toBeGreaterThan(0.2)
      expect(Math.abs(px - 2 * radius * pxPerUm)).toBeLessThanOrEqual(2)
      // lit, by its lumen: the top of viridis, yellow
      expect(middle[0]).toBeGreaterThan(150)
      expect(middle[2]).toBeLessThan(100)
    }
    // tree V piece by piece, up to the joints: the bottom of viridis (purple), the tree's blue
    // where the piece has no lumen value, the top of viridis (yellow); no piece's colour runs into
    // its neighbour's
    for (const x of [160, 225, 290]) {
      const purple = pixel(png, await canvasPoint(page, [x, 450, 150]))
      expect(purple[0]).toBeLessThan(110)
      expect(purple[1]).toBeLessThan(40)
      expect(purple[2]).toBeLessThan(120)
    }
    for (const x of [310, 375, 440]) {
      const blue = pixel(png, await canvasPoint(page, [x, 450, 150]))
      expect(blue[0]).toBeLessThan(100)
      expect(blue[2]).toBeGreaterThan(150)
    }
    for (const x of [460, 550, 640]) {
      const yellow = pixel(png, await canvasPoint(page, [x, 450, 150]))
      expect(yellow[0]).toBeGreaterThan(150)
      expect(yellow[2]).toBeLessThan(100)
    }
    // the pieces drawn: those which reach into the grid
    expect((await engineStats(page))?.vessels).toBe(6)
  })
}

test('the_tubes_are_coloured_by_tree_or_drawn_as_lines_or_not_at_all', async ({ page }) => {
  await openTubes(page, 'volume', '&vcolour=tree')
  await tubesDrawn(page, 2)
  await page.waitForTimeout(300)
  const png = await shot(page)
  // tree A red, tree V blue
  const a = pixel(png, await canvasPoint(page, [400, 250, 150]))
  const v = pixel(png, await canvasPoint(page, [400, 450, 150]))
  expect(a[0]).toBeGreaterThan(150)
  expect(a[2]).toBeLessThan(120)
  expect(v[2]).toBeGreaterThan(150)
  expect(v[0]).toBeLessThan(120)
  await expect(page.getByLabel('Vessel colour', { exact: true })).toHaveValue('tree')
  // lines in the Lines bar, then no tree at all; kept in the URL
  const style = page.getByLabel('Vessel style', { exact: true })
  await expect(style).toHaveValue('tubes')
  // (a change of the style shows in the next frame the volume view draws, which on CI's software
  // GPU took more than the default 5 s of expect.poll once: 30 s, as for the first vessels drawn
  // in the tests above)
  const slow = { timeout: 30_000 }
  await style.selectOption('lines')
  await expect
    .poll(async () => {
      const s = await engineStats(page)
      return [s?.tubes, s?.vessels]
    }, slow)
    .toEqual([0, 6])
  await expect(page).toHaveURL(/[?&]vstyle=lines(&|$)/)
  // a panel which draws no vessels at all: its colour is then nothing to choose
  await style.selectOption('off')
  await expect.poll(async () => (await engineStats(page))?.vessels, slow).toBe(0)
  await expect(page).toHaveURL(/[?&]vstyle=off(&|$)/)
  await expect(page.getByLabel('Vessel colour', { exact: true })).toBeDisabled()
  await style.selectOption('lines')
  await expect.poll(async () => (await engineStats(page))?.vessels, slow).toBe(6)
  for (const tree of ['A', 'P', 'V', 'B']) {
    await page.locator(`.control-vessels [data-tree="${tree}"] input`).uncheck()
  }
  await expect.poll(async () => (await engineStats(page))?.vessels, slow).toBe(0)
  await expect(page).toHaveURL(/[?&]trees=none(&|$)/)
  // the URL alone shows the same again
  await page.reload()
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect(page.getByLabel('Vessel style', { exact: true })).toHaveValue('lines')
  await expect(page.locator('.control-vessels [data-tree="A"] input')).not.toBeChecked()
  await settled(page, 'field:ged@0')
  expect((await engineStats(page))?.vessels).toBe(0)
})

test('the_trees_filter_and_fade_the_voxel_tubes', async ({ page }) => {
  // opaque tubes of both trees, then tree A alone at half its opacity: tree V's pixels are the
  // background's, tree A's blended halfway between its opaque colour and the background
  await openTubes(page, 'volume')
  await tubesDrawn(page, 2)
  await page.waitForTimeout(300)
  const opaque = await shot(page)
  const onA = await canvasPoint(page, [525, 250, 150])
  const onV = await canvasPoint(page, [550, 450, 150])
  const background = pixel(opaque, await canvasPoint(page, [525, 350, 150]))
  expect(colourGap(pixel(opaque, onA), background)).toBeGreaterThan(60)
  expect(colourGap(pixel(opaque, onV), background)).toBeGreaterThan(60)
  await openTubes(page, 'volume', '&trees=A&vop=0.5')
  await tubesDrawn(page, 2)
  await page.waitForTimeout(300)
  const faded = await shot(page)
  expect(colourGap(pixel(faded, onV), background)).toBeLessThanOrEqual(2)
  const half = pixel(opaque, onA).map((c, k) => (c + (background[k] ?? 0)) / 2)
  expect(colourGap(pixel(faded, onA), half)).toBeLessThanOrEqual(2)
  await expect(page.getByLabel('Vessels opacity')).toHaveValue('0.5')
  await expect(page.locator('.control-vessels [data-tree="V"] input')).not.toBeChecked()
})

test('the_tubes_are_drawn_where_the_time_shown_has_no_brick', async ({ page }) => {
  // every brick of the field absent: no first picture of bricks, the tubes drawn all the same
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}tubes-only.zarr`)}&budget=64&time=0` +
      '&view=3d&mode=volume&clip=off',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect.poll(async () => (await engineStats(page))?.tubes, { timeout: 30_000 }).toBe(2)
  expect((await engineStats(page))?.resident).toBe(0)
})

test('a_course_where_every_brick_is_absent_loads_and_shows_its_gaps', async ({ page }) => {
  // no brick of ged is written: no first picture of bricks comes, and the courses wait no longer
  // than until nothing more loads, then show no value at any time
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}tubes-only.zarr`)}&budget=64&time=0` +
      '&slice=z:150&pins=400,350,150',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  const line = page.locator('.course .lane .line[data-pin="1"]')
  await expect(line).toHaveAttribute('data-values', 'NaN,NaN,NaN', { timeout: 30_000 })
  await expect(page.locator('.course-loading')).toHaveCount(0)
})

/** Every render pipeline the page makes, by label, made at once or ahead (`pipelines`). */
async function recordPipelines(page: Page, delayed = ''): Promise<void> {
  await page.addInitScript((delayed) => {
    const made: { label: string; ahead: boolean }[] = []
    ;(window as unknown as { pipelines: typeof made }).pipelines = made
    const proto = GPUDevice.prototype
    const now = Object.getOwnPropertyDescriptor(proto, 'createRenderPipeline')?.value as (
      this: GPUDevice,
      d: GPURenderPipelineDescriptor,
    ) => GPURenderPipeline
    const ahead = Object.getOwnPropertyDescriptor(proto, 'createRenderPipelineAsync')?.value as (
      this: GPUDevice,
      d: GPURenderPipelineDescriptor,
    ) => Promise<GPURenderPipeline>
    proto.createRenderPipeline = function (this: GPUDevice, d) {
      made.push({ label: d.label ?? '', ahead: false })
      return now.call(this, d)
    }
    proto.createRenderPipelineAsync = function (this: GPUDevice, d) {
      made.push({ label: d.label ?? '', ahead: true })
      const pipeline = ahead.call(this, d)
      // the pipeline `delayed` made ahead comes 2 s late: as on a slow machine
      return d.label === delayed
        ? pipeline.then(
            (p) =>
              new Promise((done) => {
                setTimeout(() => {
                  done(p)
                }, 2000)
              }),
          )
        : pipeline
    }
  }, delayed)
}

/** The labels of the pipelines made ahead (`ahead`) or at once. */
async function pipelines(page: Page, ahead: boolean): Promise<string[]> {
  const made = await page.evaluate(
    () => (window as unknown as { pipelines: { label: string; ahead: boolean }[] }).pipelines,
  )
  return made.filter((m) => m.ahead === ahead).map((m) => m.label)
}

test('the_tube_and_volume_pipelines_compile_ahead_and_only_those_drawn', async ({ page }) => {
  await recordPipelines(page)
  // a small page: the test is of the pipelines, and SwiftShader takes seconds a frame for two
  // volumes of 1280 x 720 on a busy machine
  await page.setViewportSize({ width: 480, height: 320 })
  await openTubes(page, 'volume', '&vars=ged,cells.ged')
  await tubesDrawn(page, 2)
  // the tubes and the volume over them compiled ahead, not in a frame, and the cutaway's faces
  // and their pressure lines and tag outlines
  expect((await pipelines(page, true)).sort()).toEqual([
    'tube layer',
    'tubes',
    'voxel faces',
    'voxel faces lines',
    'voxel faces lumen',
    'voxel faces tags',
    'voxel volume fs 4',
    'voxel volume fs_others 4',
  ])
  const now = await pipelines(page, false)
  expect(now).not.toContain('tubes')
  expect(now.filter((l) => l.startsWith('voxel volume fs'))).toEqual(['voxel volume fs 1'])
  // nor any pipeline of the tubes the voxel engine does not draw with
  for (const unused of ['tubes pick', 'tubes solids', 'tube layer', 'tube caps', 'tubes depth'])
    expect(now).not.toContain(unused)
})

test('the_slice_s_tag_outlines_compile_ahead', async ({ page }) => {
  // a store with tags opened on its 2D slice: the outlines' pipeline is made ahead, as the
  // store opens, none in a frame; the outlines are drawn with it
  await recordPipelines(page)
  await open(page, '&slice=z:45&time=0', 'field:ged@0', 'tagged.zarr')
  expect(await pipelines(page, true)).toContain('voxel slice tags')
  expect(await pipelines(page, false)).not.toContain('voxel slice tags')
  await page.waitForTimeout(300)
  const png = await shot(page)
  expect(pixelsOf(png, tagColour('portal_wall', TAGGED))).toBeGreaterThan(100)
})

test.describe('at 2 device px per CSS px', () => {
  test.use({ deviceScaleFactor: 2 })

  test('the_tag_outlines_scale_with_the_device_pixel_ratio', async ({ page }) => {
    // tagged.zarr's slice on a screen of 2 device px per CSS px: across the portal block's border
    // x = 200 um, the outline's line is 4 device px wide (2 CSS px, style.ts `TAG_LINE_WIDTH`)
    // in the tag's colour, its halo (`TAG_HALO`) dark on both sides of it
    await open(page, '&slice=z:45&time=0', 'field:ged@0', 'tagged.zarr')
    await page.waitForTimeout(300)
    const png = await shot(page)
    const portal = tagColour('portal_wall', TAGGED)
    const halo = TAG_HALO.colour.slice(0, 3).map((c) => Math.round(255 * c))
    const [x, y] = await canvasPoint(page, [200, 300, 45])
    const scale = png.width / ((await page.locator(CANVAS).first().boundingBox())?.width ?? 1)
    expect(scale).toBe(2)
    const row = Array.from({ length: 25 }, (_, k) => pixel(png, [scale * x - 12 + k, scale * y]))
    const lined = row.filter((c) => colourGap(c, portal) <= 3).length
    expect(lined).toBeGreaterThanOrEqual(3)
    expect(lined).toBeLessThanOrEqual(4)
    const on = row.map((c) => colourGap(c, portal) <= 3)
    const first = on.indexOf(true)
    const last = on.lastIndexOf(true)
    expect(colourGap(row[first - 2] ?? [], halo)).toBeLessThanOrEqual(3)
    expect(colourGap(row[last + 2] ?? [], halo)).toBeLessThanOrEqual(3)
  })
})

test('see_through_tubes_draw_with_their_pipeline_made_ahead', async ({ page }) => {
  // the vessels at half their opacity: their layer over the frame is drawn with the pipeline made
  // ahead, none made in a frame
  await recordPipelines(page)
  await page.setViewportSize({ width: 480, height: 320 })
  await openTubes(page, 'volume', '&vop=0.5')
  await tubesDrawn(page, 2)
  expect(await pipelines(page, true)).toContain('tube layer')
  expect(await pipelines(page, false)).not.toContain('tube layer')
  // and the layer is drawn: tree A's tube shows over the clear volume, see-through
  await page.waitForTimeout(300)
  const png = await shot(page)
  const tube = pixel(png, await canvasPoint(page, [525, 250, 150]))
  expect(colourGap(tube, pixel(png, await canvasPoint(page, [525, 350, 150])))).toBeGreaterThan(30)
})

test('the_cutaway_waits_for_its_pipeline_made_ahead', async ({ page }) => {
  // the cutaway's pipeline made ahead comes late: its first frame waits for it, not compiling
  // it at once in a frame
  await recordPipelines(page, 'voxel faces')
  await open(page, '&view=3d&mode=cutaway&time=0', 'field:ged@0')
  expect(await pipelines(page, true)).toContain('voxel faces')
  expect(await pipelines(page, false)).not.toContain('voxel faces')
})

/**
 * The pipeline `label` made ahead fails (a driver's or a shader's error); `broken`: made at once,
 * it is no pipeline either (a validation error); `'internal'`: made at once, the driver reports an
 * internal error in the error scope of that kind.
 */
async function pipelineFails(
  page: Page,
  label: string,
  broken: boolean | 'internal' = false,
): Promise<void> {
  await page.addInitScript(
    ({ label, broken }) => {
      const proto = GPUDevice.prototype
      // the error scopes open: a pipeline of `label` made at once in an 'internal' one fails there
      const scopes: { filter: GPUErrorFilter; failed: boolean }[] = []
      const push = Object.getOwnPropertyDescriptor(proto, 'pushErrorScope')?.value as (
        this: GPUDevice,
        filter: GPUErrorFilter,
      ) => undefined
      const pop = Object.getOwnPropertyDescriptor(proto, 'popErrorScope')?.value as (
        this: GPUDevice,
      ) => Promise<GPUError | null>
      proto.pushErrorScope = function (this: GPUDevice, filter) {
        scopes.push({ filter, failed: false })
        push.call(this, filter)
      }
      proto.popErrorScope = function (this: GPUDevice) {
        const scope = scopes.pop()
        const popped = pop.call(this)
        return scope?.failed ? popped.then(() => new GPUInternalError('the driver failed')) : popped
      }
      const ahead = Object.getOwnPropertyDescriptor(proto, 'createRenderPipelineAsync')?.value as (
        this: GPUDevice,
        d: GPURenderPipelineDescriptor,
      ) => Promise<GPURenderPipeline>
      const now = Object.getOwnPropertyDescriptor(proto, 'createRenderPipeline')?.value as (
        this: GPUDevice,
        d: GPURenderPipelineDescriptor,
      ) => GPURenderPipeline
      proto.createRenderPipelineAsync = function (this: GPUDevice, d) {
        return d.label === label
          ? Promise.reject(new Error('no pipeline here'))
          : ahead.call(this, d)
      }
      proto.createRenderPipeline = function (this: GPUDevice, d) {
        const fragment = d.fragment
        if (broken === 'internal' && d.label === label) {
          const internal = [...scopes].reverse().find((scope) => scope.filter === 'internal')
          if (internal) internal.failed = true
        }
        return now.call(
          this,
          broken === true && d.label === label && fragment
            ? { ...d, fragment: { ...fragment, entryPoint: 'none_such' } }
            : d,
        )
      }
    },
    { label, broken },
  )
}

test('a_cutaway_whose_pipeline_made_ahead_failed_draws_with_it_made_at_once', async ({ page }) => {
  // the cutaway's pipeline made ahead fails, made at once it is there: the cutaway draws, nothing
  // is said, and the course of a pin loads, not held for a picture that never comes
  await pipelineFails(page, 'voxel faces')
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&time=0&slice=z:45` +
      '&view=3d&mode=cutaway&pins=125,35,45',
  )
  await settled(page, 'field:ged@0')
  await expect(page.locator('.course .lane .line[data-pin="1"]')).toHaveAttribute(
    'data-values',
    '50,150,250',
    { timeout: 30_000 },
  )
  // the cut face drawn: not the page's background
  const png = await shot(page)
  expect(
    colourGap(pixel(png, await canvasPoint(page, [405, 505, 45])), pixel(png, [1, 1])),
  ).toBeGreaterThan(40)
  await expect(page.locator('.stage-errors')).toHaveCount(0)
})

test('a_cutaway_whose_pipeline_cannot_be_made_says_so', async ({ page }) => {
  // made ahead nor at once: said over the panels, the panel drawn without its faces (no invalid
  // pipeline in its frames), the course of a pin loads
  await pipelineFails(page, 'voxel faces', true)
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&time=0&slice=z:45` +
      '&view=3d&mode=cutaway&pins=125,35,45',
  )
  await expect(page.locator('.stage-errors')).toContainText(
    "Could not make the cutaway's pipeline",
    {
      timeout: 30_000,
    },
  )
  await expect(page.locator('.course .lane .line[data-pin="1"]')).toHaveAttribute(
    'data-values',
    '50,150,250',
    { timeout: 30_000 },
  )
  // the browser's own report of the broken pipeline's shader
  errors = errors.filter((e) => !/none_such|pipeline/i.test(e))
})

test('a_cutaway_whose_pipeline_fails_in_the_driver_says_so', async ({ page }) => {
  // made ahead it fails; made at once the driver reports an internal error (not a validation's):
  // said over the panels, the panel drawn without its faces, the course of a pin loads
  await pipelineFails(page, 'voxel faces', 'internal')
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&time=0&slice=z:45` +
      '&view=3d&mode=cutaway&pins=125,35,45',
  )
  await expect(page.locator('.stage-errors')).toContainText(
    "Could not make the cutaway's pipeline: the driver failed",
    { timeout: 30_000 },
  )
  await expect(page.locator('.course .lane .line[data-pin="1"]')).toHaveAttribute(
    'data-values',
    '50,150,250',
    { timeout: 30_000 },
  )
})

test('tubes_whose_pipelines_made_ahead_failed_draw_with_them_made_at_once', async ({ page }) => {
  // the tubes' opaque pipeline made ahead fails, made at once it is there: the tubes are drawn
  await pipelineFails(page, 'tubes')
  await recordPipelines(page)
  await openTubes(page, 'volume')
  await tubesDrawn(page, 2)
  // and that pipeline alone is made at once: the tube layer's and the volume's are still being
  // made ahead, and making them a second time would hold the first picture the longer
  const now = await pipelines(page, false)
  expect(now).toContain('tubes')
  expect(now).not.toContain('tube layer')
  expect(now.filter((l) => l.startsWith('voxel volume fs'))).toEqual(['voxel volume fs 1'])
  await expect(page.locator('.stage-errors')).toHaveCount(0)
})

test('a_volume_view_without_tubes_keeps_no_multisampled_targets', async ({ page }) => {
  // an iso view (multisampled) of a store without vessels, turned into a volume view: nothing
  // multisampled is drawn there, nothing is kept; no vessel controls
  await open(page, '&view=3d&mode=iso&iso=300&time=0', 'field:ged@0', 'plain.zarr')
  await expect.poll(async () => (await engineStats(page))?.iso?.level, { timeout: 30_000 }).toBe(0)
  await expect(page.locator('.control-vessels')).toHaveCount(0)
  await page.getByLabel('3D mode').selectOption('volume')
  await expect.poll(async () => (await engineStats(page))?.panelBytes, { timeout: 10_000 }).toBe(0)
})

test('the_cutaway_cuts_the_tubes', async ({ page }) => {
  // the cut at x = 400 um, the side above kept, seen from straight above in the volume mode:
  // what lies at x < 400 is cut away, every tube too, and as lines the vessels' lines
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}tubes.zarr`)}&budget=64&time=0&slice=x:400` +
      '&side=above&view=3d&mode=volume&cam=400,350,150,-90,89.4,1000',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await page.getByLabel('Range of ged', { exact: true }).selectOption('fixed')
  await page.getByLabel('Range minimum of ged').fill('1000000')
  await page.getByLabel('Range maximum of ged').fill('2000000')
  await page.getByLabel('Range maximum of ged').press('Enter')
  await tubesDrawn(page, 2)
  await page.waitForTimeout(300)
  let png = await shot(page)
  const background = pixel(png, await canvasPoint(page, [400, 350, 150]))
  for (const { y } of TUBES) {
    const kept = pixel(png, await canvasPoint(page, [500, y, 150]))
    const cut = pixel(png, await canvasPoint(page, [300, y, 150]))
    expect(colourGap(kept, background), `kept at y ${String(y)}`).toBeGreaterThan(60)
    expect(colourGap(cut, background), `cut at y ${String(y)}`).toBeLessThan(8)
  }
  await page.getByLabel('Vessel style', { exact: true }).selectOption('lines')
  await expect.poll(async () => (await engineStats(page))?.vessels).toBe(6)
  await tubesDrawn(page, 0)
  png = await shot(page)
  for (const { y } of TUBES) {
    const kept = await canvasPoint(page, [500, y, 150])
    const cut = await canvasPoint(page, [300, y, 150])
    expect(mostDifferent(png, kept, background, 2), `kept at y ${String(y)}`).toBeGreaterThan(60)
    expect(mostDifferent(png, cut, background, 2), `cut at y ${String(y)}`).toBeLessThan(8)
  }
})

test('an_iso_view_left_frees_its_buffers', async ({ page }) => {
  // the iso-surfaces' buffers and the multisampled targets go with the 2D slice
  await open(page, '&slice=z:40&time=0&view=3d&mode=iso&iso=300', 'field:ged@0')
  const stats = () => page.evaluate(() => window.voxelEngine?.stats())
  await expect.poll(async () => (await stats())?.iso?.level, { timeout: 30_000 }).toBe(0)
  expect((await stats())?.panelBytes).toBeGreaterThan(0)
  await page.getByRole('radio', { name: '2D slice' }).click()
  await expect.poll(async () => (await stats())?.panelBytes, { timeout: 10_000 }).toBe(0)
})

test('an_iso_view_of_a_time_not_written_shows_no_old_surfaces', async ({ page }) => {
  // `early` is written at the first time alone: at the second its surfaces of the first are not
  // drawn, and the panel says why
  await open(page, '&vars=early&time=0&view=3d&mode=iso&iso=300', 'field:early@0', 'gap.zarr')
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.isoShown(0)), { timeout: 30_000 })
    .toBe(true)
  await page.evaluate(() => window.voxelEngine?.setTime(1))
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.isoShown(0)), { timeout: 10_000 })
    .toBe(false)
  await expect(page.locator('.stage-notice', { hasText: /not written at this time/i })).toHaveCount(
    1,
  )
  // and it stays so
  await page.waitForTimeout(500)
  expect(await page.evaluate(() => window.voxelEngine?.isoShown(0))).toBe(false)
})

test('an_iso_panel_builds_its_surfaces_at_the_finest_whole_level', async ({ page }) => {
  // ged at 300 and 500 (1 + x + 3 y + 7 z at level 0 and time 0 spans 1 to 490 over 80 x 70 x
  // 30 voxels, so only the level of 300 has a surface): the grid's two bricks along x at level 0
  // are few enough, so the surface is built there and the canvas shows it; new values build it
  // again
  await open(
    page,
    '&slice=z:150&time=0&view=3d&mode=iso&iso=300,500&clip=off',
    'field:ged@0',
    'long.zarr',
  )
  const stats = () => page.evaluate(() => window.voxelEngine?.stats())
  await expect.poll(async () => (await stats())?.iso?.level, { timeout: 30_000 }).toBe(0)
  expect(await page.evaluate(() => window.voxelEngine?.isoVertices(0))).toBeGreaterThan(300)
  // the canvas shows the surface: pixels far from the page's background
  const png = await shot(page)
  const background = pixel(png, [1, 1])
  let shown = 0
  for (let y = 0; y < png.height; y += 2)
    for (let x = 0; x < png.width; x += 2) {
      if (colourGap(pixel(png, [x, y]), background) > 40) shown++
    }
  expect(shown / ((png.width / 2) * (png.height / 2))).toBeGreaterThan(0.02)
  // the panel's iso fields: 300 and 500 from the URL, the third of the range's default; a value
  // typed in, the others emptied (none), the surfaces built again
  const level = (k: number) => page.getByLabel(`Iso level ${String(k)} of ged`, { exact: true })
  await expect(level(1)).toHaveValue('300')
  await expect(level(2)).toHaveValue('500')
  await level(1).fill('200')
  await level(1).press('Enter')
  for (const k of [2, 3]) {
    await level(k).fill('')
    await level(k).press('Enter')
  }
  await expect(page).toHaveURL(/[?&]iso=200,off,off(&|$)/)
  await expect
    .poll(async () => (await stats())?.iso?.key ?? '', { timeout: 30_000 })
    .toContain('[200]')
})

test('another_budget_makes_the_atlas_again_at_the_view_shown', async ({ page }) => {
  await open(page, '&vars=ged,cells.ged&time=60', 'field:ged@1 cells:ged@1')
  const bytes = () => page.evaluate(() => window.voxelEngine?.stats()?.atlasBytes ?? 0)
  const before = await bytes()
  expect(before).toBeGreaterThan(0)
  await page.evaluate(() =>
    document.querySelector('voxstrata-viewer')?.setAttribute('budget', '32'),
  )
  await expect.poll(bytes, { timeout: 30_000 }).toBeLessThan(before)
  await settled(page, 'field:ged@1 cells:ged@1')
})

test('a_budget_which_is_none_is_said_and_the_default_used', async ({ page }) => {
  for (const budget of ['abc', '-5']) {
    await page.goto(`/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=${budget}`)
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await settled(page, 'field:ged@2')
    await expect(page.locator('.stage-notice')).toHaveText([
      `The budget ${budget} is not a number of MiB above 0: 256 MiB are used.`,
    ])
  }
})

test('the_tool_bar_offers_its_voxels_edges_off_and_no_tissue_opacity', async ({ page }) => {
  // a voxel store's edges are its voxels' (off at first); it has no tissue opacity
  await open(page)
  await expect(page.getByRole('checkbox', { name: 'Edges' })).not.toBeChecked()
  await expect(page.getByLabel('Tissue opacity')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Fit view' })).toBeVisible()
})

test('a_failed_brick_is_shown_to_the_user', async ({ page }) => {
  await page.goto(`/?result=${encodeURIComponent(`${server.url}broken.zarr`)}&budget=64&time=0`)
  await expect(page.locator('.stage-errors')).toContainText('failed to load', { timeout: 30_000 })
})

// playback: the play bar of the FEM viewer on the voxel engine's clock and plan

const play = (page: Page): Locator => page.getByRole('button', { name: 'Play' })
const pause = (page: Page): Locator => page.getByRole('button', { name: 'Pause' })
const speed = (page: Page): Locator => page.getByLabel('Speed')
/** What a panel the atlas holds only in part at rest says (voxel-shell.ts). */
const HELD_IN_PART =
  'The GPU budget holds the picture only in part: open with a larger budget (MiB).'
const playNote = (page: Page): Locator => page.locator('.play-note[role="status"]')
/** The time index the slider shows. */
const shownTime = async (page: Page): Promise<number> => Number(await timeSlider(page).inputValue())
/** Playback's steps so far: the time stepped to and when (ms). */
const steps = (page: Page) => page.evaluate(() => window.voxelEngine?.playback().steps ?? [])
const stepCount = async (page: Page): Promise<number> => (await steps(page)).length
/**
 * A step taken on time: in the first frame at its beat (8 ms early at most, as the clock takes
 * it); a frame before it found it due with its time not there yet where not.
 */
const onTime = (s: { at: number; due: number; after: number }): boolean =>
  s.at >= s.due - 8 && s.after < s.due - 8

/** Opens `long.zarr` (12 times, 10 s apart) at time index `time`, its 2D slice. */
async function openLong(page: Page, time: number, vars = ''): Promise<void> {
  const drawn = (vars ? vars.split(',') : ['ged'])
    .map((name) => `${name === 'mri' ? 'imaging' : 'field'}:${name}@${String(time)}`)
    .join(' ')
  await open(page, `&time=${String(10 * time)}${vars ? `&vars=${vars}` : ''}`, drawn, 'long.zarr')
}

/** Every chunk of `long.zarr`'s fields 3 s on its way: a few bricks a second. */
async function slowStore(page: Page): Promise<void> {
  await page.route(/long\.zarr\/fields\/.*\/c\//, async (route) => {
    await new Promise((done) => setTimeout(done, 3000))
    await route.continue()
  })
}

test('playback_advances_the_time', async ({ page }) => {
  await open(page, '&time=0&view=3d&mode=volume', 'field:ged@0')
  await play(page).click()
  await expect.poll(() => shownTime(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(1)
})

test('autoplay_starts_playback_by_itself', async ({ page }) => {
  // the landing page of the docs opens its example playing (`autoplay="1"`)
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}a.zarr`)}&budget=64&time=0&view=3d&mode=volume&autoplay=1`,
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect(pause(page)).toBeVisible({ timeout: 20_000 })
  await expect.poll(() => shownTime(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(1)
})

test('autoplay_keeps_still_for_a_reader_who_asks_for_reduced_motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await open(page, '&time=0&view=3d&mode=volume&autoplay=1', 'field:ged@0')
  await expect(play(page)).toBeVisible()
  expect(await shownTime(page)).toBe(0)
})

test('a_fresh_view_opens_where_its_first_image_shows_the_most', async ({ page }) => {
  // no time in the URL: the dose's largest values, at 120 s, not its first time's zeros
  await open(page, '', 'field:ged@2', 'dose.zarr')
  await expect(timeSlider(page)).toHaveValue('2')
  await expect(page.locator('.time-now')).toHaveText('120 s')
  // a time the URL names is kept, the first one too
  await open(page, '&time=0', 'field:ged@0', 'dose.zarr')
  await expect(timeSlider(page)).toHaveValue('0')
})

test('a_store_opened_later_opens_where_its_image_shows_the_most', async ({ page }) => {
  await page.goto('/?budget=64')
  await page.getByLabel('Result URL').fill(`${server.url}dose.zarr`)
  await page.getByRole('button', { name: 'Open', exact: true }).click()
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@2')
  await expect(timeSlider(page)).toHaveValue('2')
})

test('playback_loops_to_the_first_time', async ({ page }) => {
  await openLong(page, 9)
  const loop = page.getByRole('button', { name: 'Loop' })
  // looping, as an FEM result plays
  await expect(loop).toHaveAttribute('aria-pressed', 'true')
  await speed(page).selectOption('10')
  await play(page).click()
  // past the last time (11) to the first, and on
  await expect
    .poll(async () => (await steps(page)).map((s) => s.time).join(','), { timeout: 20_000 })
    .toContain('10,11,0,1')
  // without the loop it stops at the last time; Play there shows the first at once, and plays on
  // from it
  await loop.click()
  await expect(loop).toHaveAttribute('aria-pressed', 'false')
  await expect(play(page)).toBeVisible({ timeout: 20_000 })
  expect(await page.evaluate(() => window.voxelEngine?.playback().playing)).toBe(false)
  await expect(timeSlider(page)).toHaveValue('11')
  const before = await stepCount(page)
  await speed(page).selectOption('0.5')
  await play(page).click()
  await expect(timeSlider(page)).toHaveValue('0')
  expect(await stepCount(page)).toBe(before)
  await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThan(before)
  expect((await steps(page)).at(before)?.time).toBe(1)
})

test('playback_at_a_speed_steps_at_its_interval', async ({ page }) => {
  await openLong(page, 0)
  // 2 a second at first, as an FEM result plays
  await expect(speed(page)).toHaveValue('2')
  await expect(speed(page).locator('option')).toHaveText(['0.5/s', '1/s', '2/s', '5/s', '10/s'])
  await speed(page).selectOption('5')
  expect(await page.evaluate(() => window.voxelEngine?.playback().speed)).toBe(5)
  await play(page).click()
  // a step on time: in the first frame at its beat (8 ms early at most), no frame before it found
  // it due with its time not there yet. The bricks of the times ahead are asked for at Play: the
  // first steps may wait for them (on a loaded machine), from the first on time on every one is
  await expect
    .poll(
      async () => {
        const all = await steps(page)
        const from = all.findIndex(onTime)
        return from < 0 ? 0 : all.length - from
      },
      { timeout: 20_000 },
    )
    .toBeGreaterThanOrEqual(7)
  const taken = await steps(page)
  expect(taken.slice(0, 7).map((s) => s.time)).toEqual([1, 2, 3, 4, 5, 6, 7])
  // on the beat, 200 ms apart: when the machine's frames come late (SwiftShader on a loaded
  // machine), a step comes with its frame and the beat stays, unless the frame is a whole
  // interval late, from which the beat starts again (no burst to catch up). The wall clock
  // between steps is the frames', which the timing gates (voxel.perf.ts) measure
  const from = taken.findIndex(onTime)
  const kept = taken.slice(from, from + 7)
  const seen = taken
    .map(
      (s) =>
        `${String(s.time)}: due ${s.due.toFixed(0)}, at ${s.at.toFixed(0)}, after ${s.after.toFixed(0)}`,
    )
    .join('; ')
  kept.forEach((s, k) => {
    expect(onTime(s), seen).toBe(true)
    const before = kept[k - 1]
    if (!before) return
    const beat = before.at - before.due > 200 ? before.at + 200 : before.due + 200
    expect(s.due, seen).toBeCloseTo(beat, 6)
  })
  // each step's time had arrived when it was drawn, and no note: the store keeps 5/s
  expect(
    await page.evaluate(() => {
      const root = document.querySelector('voxstrata-viewer')?.shadowRoot
      const slider = root?.querySelector<HTMLInputElement>('input[aria-label="Time"]')
      return window.voxelEngine?.readyAt(Number(slider?.value))
    }),
  ).toBe(true)
  await expect(playNote(page)).toHaveText('')
})

test('a_store_too_slow_for_the_speed_slows_playback_and_says_so', async ({ page }) => {
  // opened at the store's own pace, then every chunk 3 s on its way: a few bricks a second, too
  // few for 10 times a second of two images even at their coarsest (opened through the slow
  // store, a loaded machine spent the test's minute before Play)
  await openLong(page, 0, 'ged,mri')
  await slowStore(page)
  await speed(page).selectOption('10')
  await play(page).click()
  // waiting first, then the rate of the last steps
  await expect(playNote(page)).toContainText('The store cannot keep 10/s', { timeout: 20_000 })
  await expect.poll(() => stepCount(page), { timeout: 60_000 }).toBeGreaterThanOrEqual(5)
  await expect(playNote(page)).toContainText('The store cannot keep 10/s: playing at')
  const taken = await steps(page)
  const gaps = taken.slice(1).map((s, k) => s.at - (taken[k]?.at ?? 0))
  // slower than the speed's 100 ms, yet every step's time there when it was drawn
  expect(gaps.reduce((a, b) => a + b, 0) / gaps.length).toBeGreaterThan(110)
  expect(
    await page.evaluate(() => {
      const steps = window.voxelEngine?.playback().steps ?? []
      return window.voxelEngine?.readyAt(steps.at(-1)?.time ?? -1)
    }),
  ).toBe(true)
  await pause(page).click()
  await expect(playNote(page)).toHaveText('')
})

/** Watches the playback note in the page each frame: every text it shows, until `notesSeen`. */
async function watchNote(page: Page): Promise<void> {
  await page.evaluate(() => {
    const seen: string[] = []
    const w = window as unknown as { notesSeen: string[]; stopNotes: boolean }
    w.notesSeen = seen
    w.stopNotes = false
    const look = () => {
      const note = window.voxelEngine?.playback().note ?? ''
      if (note && !seen.includes(note)) seen.push(note)
      if (!w.stopNotes) requestAnimationFrame(look)
    }
    requestAnimationFrame(look)
  })
}

async function notesSeen(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const w = window as unknown as { notesSeen: string[]; stopNotes: boolean }
    w.stopNotes = true
    return w.notesSeen
  })
}

/**
 * Plays once through every time of the store (it loops), until the note is gone: the bricks of
 * the times ahead are asked for at Play, and on a loaded machine the first steps may wait for
 * them, which the note rightly says of the store. After the first round every time is held: no
 * step waits for its time.
 */
async function playEveryTimeOnce(page: Page): Promise<void> {
  await play(page).click()
  await expect
    .poll(async () => (await steps(page)).some((s) => s.time === 0), { timeout: 30_000 })
    .toBe(true)
  await expect(playNote(page)).toHaveText('', { timeout: 20_000 })
}

/**
 * Every frame of the page made `ms` slower, as on SwiftShader with one CPU (CI): a step comes on
 * the first frame past its beat, late by up to a frame, its time there all along.
 */
async function slowFrames(page: Page, ms: number): Promise<void> {
  await page.evaluate((ms) => {
    const slow = () => {
      const until = performance.now() + ms
      while (performance.now() < until) {
        // the frame's work
      }
      requestAnimationFrame(slow)
    }
    requestAnimationFrame(slow)
  }, ms)
}

test('playback_after_a_hidden_page_says_nothing_of_the_store', async ({ page }) => {
  await openLong(page, 0)
  await playEveryTimeOnce(page)
  await watchNote(page)
  // slow frames: no step is late for want of its time, and no word of a slow store
  await slowFrames(page, 120)
  const playing = await stepCount(page)
  await expect.poll(() => stepCount(page)).toBeGreaterThanOrEqual(playing + 2)
  // the page hidden for 3 s (a headless page keeps its frames: hidden as a browser tells it)
  const hide = (hidden: boolean) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, 'hidden', { value: hidden, configurable: true })
      Object.defineProperty(document, 'visibilityState', {
        value: hidden ? 'hidden' : 'visible',
        configurable: true,
      })
      document.dispatchEvent(new Event('visibilitychange'))
    }, hidden)
  await hide(true)
  const before = await stepCount(page)
  await page.waitForTimeout(3000)
  expect(await stepCount(page)).toBe(before)
  await hide(false)
  // on the beat again from the return, with no word of a slow store
  await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(before + 5)
  expect(await notesSeen(page)).toEqual([])
})

test('playback_holds_while_the_time_is_dragged', async ({ page }) => {
  await openLong(page, 0)
  await playEveryTimeOnce(page)
  await watchNote(page)
  // slow frames: no step is late for want of its time, and no word of a slow store
  await slowFrames(page, 120)
  const box = await timeSlider(page).boundingBox()
  if (!box) throw new Error('no time slider')
  // held for 2 s on the middle of the times
  await page.mouse.move(box.x + 4, box.y + box.height / 2)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 5 })
  const held = await shownTime(page)
  const before = await stepCount(page)
  await page.waitForTimeout(2000)
  expect(await stepCount(page)).toBe(before)
  expect(await shownTime(page)).toBe(held)
  await page.mouse.up()
  // played on from where it was let go, with no word of a slow store
  await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(before + 3)
  expect((await steps(page)).at(before)?.time).toBe(held + 1)
  expect(await notesSeen(page)).toEqual([])
})

test('a_time_let_go_outside_the_slider_plays_on', async ({ page }) => {
  await openLong(page, 0)
  await play(page).click()
  await expect.poll(() => stepCount(page)).toBeGreaterThanOrEqual(1)
  // pressed on the slider, let go where the slider does not hear it (another element, as a
  // release outside the window comes): the hold ends all the same
  await page.evaluate(() => {
    const root = document.querySelector('voxstrata-viewer')?.shadowRoot
    const slider = root?.querySelector('input[aria-label="Time"]')
    slider?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, composed: true }))
    document.body.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, composed: true }))
  })
  const before = await stepCount(page)
  await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(before + 2)
})

test('the_playback_note_moves_nothing', async ({ page }) => {
  // the note over the panels, of no room of its own
  await page.setViewportSize({ width: 1024, height: 700 })
  await slowStore(page)
  await openLong(page, 0)
  await speed(page).selectOption('10')
  const note = playNote(page)
  await expect(note).toHaveCount(1)
  await expect(note).toHaveText('')
  // empty, it stays a live region in the accessibility tree (not display: none), unseen
  await expect(note).toHaveRole('status')
  await expect(note).toBeVisible()
  await expect(note).toHaveCSS('opacity', '0')
  const layout = () =>
    page.evaluate(() => {
      const root = document.querySelector('voxstrata-viewer')?.shadowRoot
      const size = (e: Element | null | undefined) => {
        const r = e?.getBoundingClientRect()
        return [r?.x, r?.y, r?.width, r?.height]
      }
      return {
        bar: size(root?.querySelector('.time-bar')),
        canvases: [...(root?.querySelectorAll('canvas') ?? [])].map(size),
      }
    })
  const still = await layout()
  await play(page).click()
  await expect(note).toContainText('The store cannot keep 10/s', { timeout: 20_000 })
  expect(await layout()).toEqual(still)
})

test('playback_never_stalls_where_flow_and_lines_fill_a_small_atlas', async ({ page }) => {
  // the volumes of two images in the 3D view (the flow and the lines over them come with the
  // Lines bar): at 3 MiB the time shown takes most of the atlas, the next time no longer fits
  // beside it even at its coarsest; at 32 MiB it does
  for (const [budget, partial] of [
    ['32', false],
    ['3', true],
  ] as const) {
    await page.goto(
      `/?result=${encodeURIComponent(`${server.url}long.zarr`)}&budget=${budget}` +
        '&time=0&view=3d&mode=volume&vars=ged,cells.ged',
    )
    await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await expect
      .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.loading ?? 1), {
        timeout: 30_000,
      })
      .toBe(0)
    await play(page).click()
    await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(4)
    const note = await page.evaluate(() => window.voxelEngine?.playback().note ?? '')
    // (a loaded machine may slow it, and that note is a true one: not the atlas's)
    if (partial) expect(note).toContain('The GPU budget holds the next times only in part')
    else expect(note).not.toContain('GPU budget')
  }
})

test('play_keeps_the_picture_until_the_first_step', async ({ page }) => {
  // two volumes in an atlas of 16 MiB (10 bricks at rest): playback's plan draws a level coarser
  // than at rest, as the next time at rest's 8 bricks have no room beside the time shown, its 2
  // a level coarser do (where not even those had, the time shown would give way at once: the
  // test below)
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}long.zarr`)}&budget=16` +
      '&time=0&view=3d&mode=volume&vars=ged,cells.ged',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@0 cells:ged@0')
  await speed(page).selectOption('0.5')
  expect(await page.evaluate(() => window.voxelEngine?.playback().coarser)).toBe(0)
  await play(page).click()
  // the first step 2 s away: the time shown drawn as at rest meanwhile
  for (let k = 0; k < 5; k++) {
    expect(await page.evaluate(() => window.voxelEngine?.playback().coarser)).toBe(0)
    expect(await stepCount(page)).toBe(0)
    await page.waitForTimeout(200)
  }
  // from the first step on, at the plan's level
  await expect.poll(() => stepCount(page), { timeout: 20_000 }).toBeGreaterThanOrEqual(1)
  expect(await page.evaluate(() => window.voxelEngine?.playback().coarser)).toBeGreaterThan(0)
})

/**
 * Opens `deep.zarr` at its first time, four z slices in an atlas of 40 MiB (36 bricks with room to
 * turn over): at rest the time shown wants 48 bricks (held in part); playing, the time shown a
 * level coarser (16) leaves the next time room for its 16 at that level too.
 */
async function openDeep(page: Page): Promise<void> {
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}deep.zarr`)}&budget=40` +
      '&time=0&vars=ged,cells.ged,ged_bile,mri',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await expect(page.locator(CANVAS)).toHaveCount(4)
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.loading ?? 1), {
      timeout: 30_000,
    })
    .toBe(0)
}

/**
 * The next `n` steps playback takes, each checked in the frame it is seen in: the times stepped to
 * whose bricks had not all arrived at playback's level, and those of which a panel's bricks were
 * left out of the atlas (drawn in part), and the notes of the budget said meanwhile.
 */
async function nextSteps(
  page: Page,
  n: number,
): Promise<{ early: number[]; cut: number[]; budget: string[] }> {
  return page.evaluate(async (n) => {
    const v = window.voxelEngine
    if (!v) throw new Error('no engine')
    const seen: number[] = []
    const early: number[] = []
    const cut: number[] = []
    const budget = new Set<string>()
    let last = v.time()
    const end = performance.now() + 20_000
    while (seen.length < n && performance.now() < end) {
      await new Promise((done) => requestAnimationFrame(done))
      const note = v.playback().note
      if (note.includes('GPU budget')) budget.add(note)
      const t = v.time()
      if (t === last) continue
      last = t
      seen.push(t)
      if (!v.readyAt(t)) early.push(t)
      if ([0, 1, 2, 3].some((i) => v.cutOf(i) > 0)) cut.push(t)
    }
    if (seen.length < n) throw new Error(`${String(seen.length)} steps in 20 s`)
    return { early, cut, budget: [...budget] }
  }, n)
}

test('a_flat_store_opens_as_a_2d_result', async ({ page }) => {
  // a store one voxel thick along z (16 x 16 x 1 voxels, a 2D lobule's) is a 2D result: no 3D
  // switch in the slice bar (nor the bar), its one layer drawn without a note, its tissue about
  // the middle of the picture; a click pins a point of x and y alone
  await open(page, '', 'field:S@1', 'flat16.zarr')
  await expect(page.getByRole('radio', { name: '3D view' })).toHaveCount(0)
  await expect(page.getByLabel('Slice position, µm')).toHaveCount(0)
  await expect(page.locator('.stage-notice')).toHaveCount(0)
  const png = await shot(page)
  const background = pixel(png, [1, 1])
  // fitted about the canvas's middle: the grid's centre (80, 80) um there, in screen terms
  const rect0 = await page.locator(CANVAS).first().boundingBox()
  if (!rect0) throw new Error('no canvas')
  const [cx, cy] = await canvasPoint(page, [80, 80, 5])
  expect(Math.abs(cx - rect0.width / 2)).toBeLessThanOrEqual(1)
  expect(Math.abs(cy - rect0.height / 2)).toBeLessThanOrEqual(1)
  // a voxel of tissue (x 50 um, y 80 um), beside the central vein in the middle
  const [tx, ty] = await canvasPoint(page, [55, 85, 5])
  expect(colourGap(pixel(png, [tx, ty]), background)).toBeGreaterThan(16)
  const heard = await hearPins(page)
  const rect = await page.locator(CANVAS).first().boundingBox()
  if (!rect) throw new Error('no canvas')
  await page.mouse.click(rect.x + tx, rect.y + ty)
  await expect.poll(heard).toHaveLength(1)
  const [pin] = await heard()
  expect(pin).toMatch(/^\d+(\.\d)?,\d+(\.\d)?$/)
  const [x, y] = (pin ?? '').split(',').map(Number)
  expect(Math.abs((x ?? 0) - 55)).toBeLessThan(10)
  expect(Math.abs((y ?? 0) - 85)).toBeLessThan(10)
  await expect(page).toHaveURL(/[?&]pins=[\d.]+,[\d.]+(&|$)/)
  await expect(page.locator('.pin-where')).toHaveText(/^Point 1: x [\d.]+, y [\d.]+ µm$/)
  // its course reads the layer's middle
  await expect(page.locator('.course .line')).toHaveCount(1, { timeout: 30_000 })
})

test('a_flat_store_reads_and_draws_its_stored_values', async ({ page }) => {
  // flat.zarr (100 x 80 x 1 voxels of 10 um, a 2D lobule's) at 60 s: the probe at a voxel's
  // centre reads its stored value at level 0, and the picture there is that value's colour
  await open(page, '&time=60', 'field:S@1', 'flat.zarr')
  await expect(page.locator('.stage-notice')).toHaveCount(0)
  const rect = await page.locator(CANVAS).first().boundingBox()
  if (!rect) throw new Error('no canvas')
  const row = page.locator('.probe-cursor[data-layer="field:S"]')
  // voxels of tissue, away from the veins
  for (const [x, y] of [
    [35, 40],
    [30, 25],
    [70, 60],
  ] as const) {
    const [cx, cy] = await canvasPoint(page, [10 * x + 5, 10 * y + 5, 5])
    await page.mouse.move(rect.x + cx, rect.y + cy)
    // within the rounding of the pointer's position (the value grows by 0.5 a voxel along x)
    await expect
      .poll(async () => Number(await row.getAttribute('data-value')))
      .toBeCloseTo(flatValue(0, 1, x, y), 4)
    await expect(row.locator('.probe-level')).toHaveText('level 0')
  }
  await page.mouse.move(rect.x + rect.width / 2, rect.y + rect.height + 200)
  // drawn over a fixed range: each pixel at a voxel's centre its value's colour
  const [lo, hi] = [20, 80]
  await page.getByLabel('Range of S', { exact: true }).selectOption('fixed')
  await page.getByLabel('Range minimum of S').fill(String(lo))
  await page.getByLabel('Range maximum of S').fill(String(hi))
  await page.getByLabel('Range maximum of S').press('Enter')
  await expect(viewer(page)).toHaveAttribute('data-drawn-range', `${String(lo)},${String(hi)}`)
  await settled(page, 'field:S@1')
  const png = await shot(page)
  const viridis = colormaps.viridis
  for (const [x, y] of [
    [35, 45],
    [40, 30],
    [65, 50],
  ] as const) {
    const at = await canvasPoint(page, [10 * x + 5, 10 * y + 5, 5])
    const want = sampleColormap(viridis, (flatValue(0, 1, x, y) - lo) / (hi - lo))
    expect(colourGap(pixel(png, at), want), `voxel ${String(x)}, ${String(y)}`).toBeLessThanOrEqual(
      tableStep(viridis) + 2,
    )
  }
})

test('a_store_flat_along_x_says_why_its_volume_draws_nothing', async ({ page }) => {
  // one voxel thick along x: a 3D result, whose volume and iso-surfaces cannot draw it
  await open(page, '&view=3d&mode=volume', 'field:ged@2', 'flat-x.zarr')
  const says = (what: string) =>
    `${what} more than one layer, and this store is one voxel thick along x: the slice view shows it.`
  await expect(page.locator('.stage-notice')).toContainText(says('The volume view needs'))
  await page.getByLabel('3D mode').selectOption('iso')
  await expect(page.locator('.stage-notice')).toContainText(says('Iso-surfaces need'))
})

test('a_panel_the_atlas_holds_in_part_at_rest_says_so', async ({ page }) => {
  // four slices of level 0 in an atlas of 40 MiB: some panels drawn coarser in part, said as
  // playback says it of the times it plays; playing, playback's note says it instead
  const said = page.locator('.stage-notice', { hasText: HELD_IN_PART })
  await openDeep(page)
  const cut = await page.evaluate(() => [0, 1, 2, 3].map((i) => window.voxelEngine?.cutOf(i) ?? 0))
  expect(cut.some((n) => n > 0)).toBe(true)
  const labels = await page.locator('.view-panel-label').allTextContents()
  // the variables by name, without their units
  const named = labels.filter((_, i) => (cut[i] ?? 0) > 0).map((l) => l.replace(/ \(.*\)$/, ''))
  await expect(said).toHaveText(
    named.length === labels.length ? HELD_IN_PART : `${named.join(', ')}: ${HELD_IN_PART}`,
  )
  await play(page).click()
  await expect(said).toHaveCount(0)
  await pause(page).click()
  await expect(said).toHaveCount(1)
  // an atlas which holds the four slices says nothing
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}deep.zarr`)}&budget=256` +
      '&time=0&vars=ged,cells.ged,ged_bile,mri',
  )
  await settled(page, 'field:ged@0 cells:ged@0 field:ged_bile@0 imaging:mri@0')
  await expect(page.locator('.stage-notice')).toHaveCount(0)
})

test('a_time_shown_that_fills_the_atlas_gives_way_to_playback', async ({ page }) => {
  // on play the time shown gives way to the least level at which the next time fits beside it
  // (level 1 of 0 to 2, not the coarsest), so the next time loads whole, the first steps wait for
  // it, and the plan holds from Play on (no note of the budget)
  await openDeep(page)
  await play(page).click()
  expect(await page.evaluate(() => window.voxelEngine?.playback().coarser)).toBe(1)
  expect(await nextSteps(page, 3)).toEqual({ early: [], cut: [], budget: [] })
})

test('every_step_shows_its_time_whole_after_a_new_speed_and_a_time_picked', async ({ page }) => {
  // a step only to a time whose bricks have arrived at playback's level, none left out: after a
  // new speed (a new plan) and a time the user picks while playing (shown at the plan's level)
  await openDeep(page)
  await play(page).click()
  const whole = { early: [], cut: [], budget: [] }
  expect(await nextSteps(page, 2)).toEqual(whole)
  await speed(page).selectOption('5')
  expect(await nextSteps(page, 3)).toEqual(whole)
  await page.evaluate(() => window.voxelEngine?.setTime(1))
  expect(await nextSteps(page, 3)).toEqual(whole)
})

test('playback_colours_the_tubes_of_the_times_ahead_before_their_steps', async ({ page }) => {
  // the tubes' colours of each time ahead worked out while the page is idle: a step sets them
  // ready made instead of working them out in its frame
  await page.goto(
    `/?result=${encodeURIComponent(`${server.url}long.zarr`)}&budget=64` +
      '&time=0&view=3d&mode=volume&vars=ged',
  )
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@0')
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tubes ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0)
  expect(await page.evaluate(() => window.voxelEngine?.stats()?.coloursReady)).toBe(0)
  await speed(page).selectOption('1')
  await play(page).click()
  await expect.poll(() => stepCount(page), { timeout: 30_000 }).toBeGreaterThanOrEqual(4)
  // the first step may come before the page was idle; the later ones find theirs made
  expect(
    await page.evaluate(() => window.voxelEngine?.stats()?.coloursReady),
  ).toBeGreaterThanOrEqual(2)
})

test('a_panel_added_while_playing_is_waited_for', async ({ page }) => {
  await openLong(page, 0)
  // the new panel's image 3 s on its way
  await page.route(/long\.zarr\/fields\/mri\/.*\/c\//, async (route) => {
    await new Promise((done) => setTimeout(done, 3000))
    await route.continue()
  })
  await play(page).click()
  await expect.poll(() => stepCount(page)).toBeGreaterThanOrEqual(1)
  await page.getByRole('button', { name: 'Add variable' }).click()
  await page.getByRole('menuitem', { name: 'mri' }).click()
  await expect(page.locator(CANVAS)).toHaveCount(2)
  // the next time is not there for the panel just added: playback waits for it
  const at = await shownTime(page)
  expect(await page.evaluate((t) => window.voxelEngine?.readyAt(t + 1), at)).toBe(false)
  const before = await stepCount(page)
  await page.waitForTimeout(1500)
  expect(await stepCount(page)).toBeLessThanOrEqual(before + 1)
  // and plays on once it has arrived
  await expect.poll(() => stepCount(page), { timeout: 30_000 }).toBeGreaterThan(before + 2)
})

test('a_store_with_an_image_written_at_one_time_offers_every_time', async ({ page }) => {
  // the store is written whole: its three times, though `early` is written at the first alone
  await open(page, '&vars=early,ged&time=0', 'field:early@0 field:ged@0', 'gap.zarr')
  await expect(timeSlider(page)).toHaveAttribute('max', '2')
  // nothing more to look for: no refresh offered
  await expect(page.locator('.state .status')).toHaveText('3 times')
  await expect(page.locator('.state button')).toHaveCount(0)
  await page.evaluate(() => window.voxelEngine?.setTime(1))
  await settled(page, 'field:early@1 field:ged@1')
  await expect(timeSlider(page)).toHaveAttribute('aria-valuetext', '60 s')
  // `early` at a time it is not written at: nothing of the first time's values
  const blank = await shot(page, 0)
  await page.evaluate(() => window.voxelEngine?.setTime(0))
  await settled(page, 'field:early@0 field:ged@0')
  const drawn = await shot(page, 0)
  const centre: [number, number] = [blank.width / 2, blank.height / 2]
  expect(pixel(blank, centre)).not.toEqual(pixel(drawn, centre))
})

test('the_time_bar_reads_as_it_shows', async ({ page }) => {
  await openLong(page, 3)
  // Play's state is its name alone (no pressed state beside it); the slider reads in seconds
  await expect(play(page)).not.toHaveAttribute('aria-pressed')
  await expect(timeSlider(page)).toHaveAttribute('aria-valuetext', '30 s')
  await play(page).click()
  await expect(pause(page)).not.toHaveAttribute('aria-pressed')
})

test('stepping_through_many_times_keeps_the_tables_bounded', async ({ page }) => {
  await openLong(page, 0)
  for (let t = 1; t < 12; t++) {
    await page.evaluate((t) => window.voxelEngine?.setTime(t), t)
    await expect
      .poll(() => page.evaluate((t) => window.voxelEngine?.shownAt(t), t), { timeout: 30_000 })
      .toBe(true)
  }
  // the tables of the times no longer shown are dropped after about 2 s of frames
  await expect
    .poll(() => page.evaluate(() => window.voxelEngine?.stats()?.tables ?? 99), {
      timeout: 30_000,
    })
    .toBeLessThanOrEqual(3)
})

// The colour scale of a voxel panel: linear or log by default as a sample of its values (the
// coarsest bricks of the time it opens at) has it, decided before the first picture; the log
// switch of its legend on a range from 0 starts at the bulk's low.

/** The legend of the first panel and its log switch. */
const legend = (page: Page): Locator => page.locator('.legend').first()
const logSwitch = (page: Page): Locator =>
  legend(page).getByRole('checkbox', { name: 'Log scale of ged' })

test('a_field_whose_least_voxel_is_far_below_its_bulk_opens_on_a_linear_range', async ({
  page,
}) => {
  // the stored ranges' lows are each time's least voxel: the sample of the values decides, its
  // bulk within a decade: linear, not log from the least voxel up (every panel solid yellow)
  await open(page, '&view=3d&mode=iso', 'field:ged@0', 'remote.zarr')
  await expect(viewer(page)).toHaveAttribute('data-drawn-scale', 'linear')
  await expect(logSwitch(page)).not.toBeChecked()
  // from the zero a voxel's few molecules are, to the bulk's top
  await expect(legend(page)).toHaveAttribute('data-lo', '0')
  expect(Number(await legend(page).getAttribute('data-hi'))).toBeCloseTo(0.495, 6)
  await expect(legend(page).locator('.tick-lo')).toHaveText('0.00 mM')
  await expect(legend(page).locator('.tick-hi')).toHaveText('0.495 mM')
  // the iso values where the values are, not evenly from 1e-40
  const levels = await legend(page)
    .locator('.iso-body input')
    .evaluateAll((inputs) => inputs.map((i) => Number((i as HTMLInputElement).value)))
  expect(levels).toHaveLength(3)
  for (const v of levels) {
    expect(v).toBeGreaterThan(0.1)
    expect(v).toBeLessThan(0.5)
  }
})

test('a_range_that_turns_log_with_its_sample_is_log_from_the_first_picture', async ({ page }) => {
  // the sample's bricks (the coarsest) arrive after one of the panel's finer ones: the panel waits
  // for them (at most 0.7 s), so its first picture is in the log range it keeps, not linear and log
  // after it. Every scale drawn is seen, from the page's first frame on.
  fineAnswered = new Promise((done) => (answerFine = done))
  await page.addInitScript(() => {
    const seen: boolean[] = []
    ;(window as unknown as { scalesSeen: boolean[] }).scalesSeen = seen
    const look = () => {
      const log = window.voxelEngine?.drawnLog(0)
      if (log !== undefined && seen.at(-1) !== log) seen.push(log)
      requestAnimationFrame(look)
    }
    requestAnimationFrame(look)
  })
  await page.goto(`/?result=${encodeURIComponent(`${sampled.url}decades.zarr`)}&budget=64&time=0`)
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@0')
  await expect(viewer(page)).toHaveAttribute('data-drawn-scale', 'log')
  // the frame which drew it seen too (the look runs on the frame after a draw)
  const scalesSeen = () =>
    page.evaluate(() => (window as unknown as { scalesSeen: boolean[] }).scalesSeen)
  await expect.poll(async () => (await scalesSeen()).length).toBeGreaterThan(0)
  expect(await scalesSeen()).toEqual([true])
  await expect(logSwitch(page)).toBeChecked()
  await expect(legend(page).locator('.note')).toContainText('log')
})

test('a_voxel_log_range_is_the_same_whichever_time_the_session_opened_at', async ({ page }) => {
  // the bulk's low end comes from the sample of the last time written (2: three times the values
  // of time 0), not of the time the session opened at
  const lows: number[] = []
  for (const t of [0, 2]) {
    await open(page, `&time=${String(60 * t)}`, `field:ged@${String(t)}`, 'growing.zarr')
    await expect(legend(page)).toHaveAttribute('data-lo', '0')
    await logSwitch(page).check()
    await expect(viewer(page)).toHaveAttribute('data-drawn-scale', 'log')
    await expect(viewer(page)).toHaveAttribute('data-busy', 'false')
    await expect(legend(page).locator('.note')).toHaveText(
      "Range of all 3 times, log from the bulk's low end",
    )
    lows.push((await page.evaluate(() => window.voxelEngine?.rangeOf(0)))?.[0] ?? NaN)
  }
  expect(lows[1]).toBe(lows[0])
  // the coarsest level's 1st percentile at time 2: 3 (0.1 + 0.005 x) near x = 0
  expect(lows[0]).toBeGreaterThan(0.29)
  expect(lows[0]).toBeLessThan(0.33)
})

test('the_sample_of_the_last_time_is_read_with_the_first_bricks_shown', async ({ page }) => {
  // deep.zarr: 3 levels, 6 times; opened at the first, its sample is of the last (index 5). The
  // panel waits for it (at most 0.7 s), so it is among the first bricks asked for, not behind
  // the picture's own and the next time's: with no brick answered yet, it is asked for
  let release = () => undefined as unknown
  deepHeld = new Promise((done) => (release = done))
  const asked: string[] = []
  page.on('request', (r) => {
    const path = r.url().split('deep.zarr')[1]
    if (path?.includes('/c/')) asked.push(path)
  })
  try {
    await page.goto(`/?result=${encodeURIComponent(`${sampled.url}deep.zarr`)}&budget=64&time=0`)
    await expect
      .poll(() => asked.some((p) => p.startsWith('/fields/ged/2/c/5/')), { timeout: 15_000 })
      .toBe(true)
  } finally {
    release()
  }
  await expect(viewer(page)).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
  await settled(page, 'field:ged@0')
})

test('log_ticked_on_a_range_from_0_starts_at_the_bulk_s_low', async ({ page }) => {
  // the linear default of remote.zarr from 0: log from 0 would draw every voxel at the top, the
  // panel solid; its low is the sample's 1st percentile instead
  await open(page, '', 'field:ged@0', 'remote.zarr')
  await expect(legend(page)).toHaveAttribute('data-lo', '0')
  await logSwitch(page).check()
  await expect(viewer(page)).toHaveAttribute('data-drawn-scale', 'log')
  await expect(viewer(page)).toHaveAttribute('data-busy', 'false')
  await expect(legend(page).locator('.note')).toContainText('log')
  const range = await page.evaluate(() => window.voxelEngine?.rangeOf(0))
  expect(range?.[0]).toBeGreaterThan(0.09)
  expect(range?.[0]).toBeLessThan(0.2)
  expect(Number(await legend(page).getAttribute('data-lo'))).toBe(range?.[0])
})

// The side panel of a voxel store, as the FEM viewer's: a colour bar per variable with the range
// modes, the information of each image, the totals over time and the record of the run.

test('each_voxel_variable_has_a_colour_bar_with_the_fem_range_modes', async ({ page }) => {
  await open(page, '&vars=ged,cells.ged&time=0', 'field:ged@0 cells:ged@0')
  await expect(page.locator('.legend')).toHaveCount(2)
  await expect(page.locator('.legend .bar')).toHaveCount(2)
  const mode = page.getByLabel('Range of ged', { exact: true })
  await expect(mode.locator('option')).toHaveText(['Auto, this time', 'Auto, all times', 'Fixed'])
  // this time: the finest level's range at t 0 (1 to 1 + 127 + 3 * 63 + 7 * 7); all times: to t 2
  await mode.selectOption('time')
  await expect(page.locator('.legend').first()).toHaveAttribute('data-hi', '366')
  await mode.selectOption('all')
  await expect(page.locator('.legend').first()).toHaveAttribute('data-hi', '566')
  await page.getByLabel('Range minimum of ged').fill('0')
  await page.getByLabel('Range maximum of ged').fill('500')
  await page.getByLabel('Range maximum of ged').press('Enter')
  await expect(mode).toHaveValue('fixed')
  await expect(viewer(page)).toHaveAttribute('data-drawn-range', /^0,500 /)
  // the other panel's legend keeps its own mode and range: cells.ged's values are ged's, over all
  // times (566), not ged's Fixed 500
  await expect(
    page.locator('.legend').nth(1).locator('select[aria-label^="Range of"]'),
  ).toHaveValue('all')
  await expect(page.locator('.legend').nth(1)).toHaveAttribute('data-hi', '566')
})

test('a_steady_voxel_property_offers_auto_and_fixed', async ({ page }) => {
  await open(page, '&vars=pressure&time=0', 'flow:pressure')
  const mode = page.getByLabel('Range of pressure', { exact: true })
  await expect(mode.locator('option')).toHaveText(['Auto', 'Fixed'])
  // its one range, from its finest level: 400 to 400 + 127
  await expect(page.locator('.legend')).toHaveAttribute('data-lo', '400')
  await expect(page.locator('.legend')).toHaveAttribute('data-hi', '527')
  await mode.selectOption('fixed')
  await page.getByLabel('Range minimum of pressure').fill('300')
  await page.getByLabel('Range maximum of pressure').fill('600')
  await page.getByLabel('Range maximum of pressure').press('Enter')
  await expect(viewer(page)).toHaveAttribute('data-drawn-range', '300,600')
})

test('the_totals_plot_shows_a_time_course', async ({ page }) => {
  await open(page, '', 'field:ged@2', 'totals.zarr')
  const totals = page.locator('.totals-plot')
  await expect(totals.getByRole('heading', { name: 'Totals over time' })).toBeVisible()
  await totals.getByRole('button', { name: 'Choose' }).click()
  await expect(totals.locator('.totals-choice input')).toHaveCount(2)
  // the store has no amount of a field: its first total, over the totals' own five times
  const line = totals.locator('.line[data-total="ged_bile.outflow.B_root"]')
  await expect(line).toHaveCount(1)
  await expect(line.locator('.point')).toHaveCount(5)
  // the amount in mol with an SI prefix, not 2.03e13 mM µm³
  await expect(totals.locator('.lane-name')).toHaveText('Amounts (µmol)')
  await expect(totals.locator('.total-value')).toHaveText('20.3\u00a0µmol')
  // the time shown, 120 s, is the totals' fifth time; at 60 s their third
  await expect(line.locator('.current')).toHaveAttribute('data-t', '4')
  await timeSlider(page).focus()
  await page.keyboard.press('ArrowLeft')
  await settled(page, 'field:ged@1')
  await expect(line.locator('.current')).toHaveAttribute('data-t', '2')
  await expect(totals.locator('.total-value')).toHaveText('10.0\u00a0µmol')
  // at the first time none has come out yet: a zero in the lane's µmol, not the bare mol
  await page.keyboard.press('Home')
  await settled(page, 'field:ged@0')
  await expect(totals.locator('.total-value')).toHaveText('0.00\u00a0µmol')
})

test('a_store_still_written_shows_its_totals_once_it_is_whole', async ({ page }) => {
  // the engine writes the totals once, at its end: a store at its first two times has none, and
  // asks for none (each request a 404 the browser logs, which afterEach fails on)
  const whole = fixture([80, 70, 30])
  const written = (times: number): VoxelFixture => ({
    ...whole,
    fields: whole.fields.map((f) => ({ ...f, written: (_level: number, t: number) => t < times })),
  })
  const writing = written(2)
  delete writing.totals
  await fixtureVoxel(join(dir, 'writing.zarr'), writing)
  await open(page, '&time=60', 'field:ged@1', 'writing.zarr')
  await expect(page.locator('.state .status')).toHaveText('2 of 3 times written')
  await page.locator('.state').getByRole('button', { name: 'Refresh' }).click()
  await expect(page.locator('.state .status')).toHaveText('2 of 3 times written')
  await expect(page.getByRole('heading', { name: 'Totals over time' })).toHaveCount(0)
  // every time written, the totals with them: the store is whole and its totals are read
  // written aside and moved in at once: a look while it is written finds the store whole or not
  await fixtureVoxel(join(dir, 'writing-next.zarr'), written(3))
  await rm(join(dir, 'writing-old.zarr'), { recursive: true, force: true })
  await rename(join(dir, 'writing.zarr'), join(dir, 'writing-old.zarr'))
  await rename(join(dir, 'writing-next.zarr'), join(dir, 'writing.zarr'))
  // the viewer looks again by itself every few seconds
  await expect(page.locator('.state .status')).toHaveText('3 times', { timeout: 15_000 })
  await expect(page.getByRole('heading', { name: 'Totals over time' })).toBeVisible()
})

test('the_about_panel_shows_the_run_s_record', async ({ page }) => {
  await open(page, '', 'field:ged@2', 'recorded.zarr')
  const button = page.getByRole('button', { name: 'About this run' })
  // a button which opens a dialog: no disclosure's triangle, which promises an expand in place
  expect(await button.evaluate((b) => getComputedStyle(b, '::before').content)).toBe('none')
  await button.click()
  const about = page.getByRole('dialog', { name: 'About this run' })
  await expect(about).toBeVisible()
  // the store's name, its URL in its tooltip
  await expect(about.locator('.store-name')).toHaveAttribute('title', `${server.url}recorded.zarr`)
  const sections = about.locator('section h3')
  await expect(sections).toHaveText([
    'Simulation',
    'Voxels',
    'Composition',
    'Run',
    'Runtimes',
    'Engine',
    'Infrastructure',
    'Settings',
  ])
  const fact = (section: string, label: string) =>
    about.locator(`[data-section="${section}"] dt:text-is("${label}") + dd`)
  // the numbers with their units
  await expect(fact('Voxels', 'Voxels')).toHaveText('168\u202f000 (80 \u00d7 70 \u00d7 30)')
  await expect(fact('Voxels', 'Voxel edge')).toHaveText('10\u00a0µm')
  await expect(fact('Composition', 'Tissue volume')).toHaveText('188\u00a0mL')
  await expect(fact('Composition', 'Blood volume')).toHaveText(
    '28.2\u00a0mL (15.0\u00a0% of the tissue)',
  )
  await expect(about.locator('[data-tree="B"] td').last()).toHaveText('12.9\u00a0µL')
  await expect(fact('Run', 'Wall time')).toHaveText('34.7\u00a0s')
  await expect(fact('Run', 'Precision')).toHaveText('double (asked for single)')
  await expect(about.locator('[data-phase="transport"] td').last()).toHaveText('27.9\u00a0s')
  await expect(fact('Runtimes', 'Host memory')).toHaveText('157\u00a0MiB at its peak')
  await expect(fact('Engine', 'Commit')).toHaveText('ede008a9dea0')
  await expect(fact('Infrastructure', 'CPU')).toHaveText(
    '12th Gen Intel(R) Core(TM) i7-12700, 20 logical CPUs',
  )
  await expect(fact('Infrastructure', 'Memory')).toHaveText('62.5\u00a0GiB')
  // the vessel set is not stored; the study is, and its link downloads its bytes
  await expect(about.locator('[data-input="Vessel set"]')).toContainText('not stored')
  const study = about.locator('[data-input="Study"]')
  await expect(study).toContainText('voxel.study.json')
  await expect(study).toContainText('1.89\u00a0KiB')
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    study.getByRole('link', { name: 'Download' }).click(),
  ])
  expect(download.suggestedFilename()).toBe('voxel.study.json')
  expect(await readFile(await download.path(), 'utf8')).toBe(
    STORED_INPUTS['inputs/voxel.study.json'],
  )
  // the settings: the study as the run loaded it
  const [resolved] = await Promise.all([
    page.waitForEvent('download'),
    about.getByRole('link', { name: 'Download study.resolved.json' }).click(),
  ])
  expect(resolved.suggestedFilename()).toBe('study.resolved.json')
  expect(await readFile(await resolved.path(), 'utf8')).toBe(
    STORED_INPUTS['inputs/study.resolved.json'],
  )
  // an input whose copy is missing says so beside its own link, nowhere else
  const model = about.locator('[data-input="Cell model"]')
  await model.getByRole('link', { name: 'Download' }).click()
  await expect(model.getByRole('alert')).toHaveText('inputs/gdeobdtpa_liver_bile.xml is missing')
  await expect(about.getByRole('alert')).toHaveCount(1)
  // the browser reports the 404 of the missing copy
  errors = errors.filter((e) => !e.includes('404'))
  await page.keyboard.press('Escape')
  await expect(about).toBeHidden()
})

test('the_mri_info_names_its_inputs_and_r1_with_sources', async ({ page }) => {
  await open(page, '&vars=mri,ged&time=0', 'imaging:mri@0 field:ged@0', 'recorded.zarr')
  // the legend's units are the description's (the arrays have none): ged's mM, none for the MRI
  // signal
  await expect(page.locator('.legend .heading')).toHaveText(['mri', 'ged (mM)'])
  await page.getByRole('button', { name: 'about mri' }).click()
  const info = page.getByRole('dialog', { name: 'about mri' })
  await expect(info).toBeVisible()
  await expect(info.locator('.long-name')).toHaveText(MRI_INFO.long_name)
  await expect(info.locator('.description')).toHaveText(MRI_INFO.description)
  await expect(info.locator('.level')).toHaveText('Made at level 1 of the pyramid.')
  await expect(info.locator('[data-input]')).toHaveText([
    'ged in blood: agent concentration',
    'cells.ged in cells: agent concentration',
    'ged_bile in bile: agent concentration',
  ])
  // every image's name alike, in the text's font: none in code font (`cells.ged` and `ged_bile`
  // read as code beside a `ged` that did not)
  await expect(info.locator('code')).toHaveCount(0)
  const fonts = await info.evaluate((dialog) => {
    const font = (e: Element): string => getComputedStyle(e).fontFamily
    return {
      text: font(dialog.querySelector('.description') ?? dialog),
      names: [...dialog.querySelectorAll('.image-name, [data-input] .name')].map(font),
    }
  })
  expect(fonts.names).toHaveLength(4)
  expect(new Set(fonts.names)).toEqual(new Set([fonts.text]))
  const r1 = info.locator('[data-parameter="r1 of ged in blood"]')
  await expect(r1.locator('td')).toHaveText(['6.4', '1/(mM s)', '[4]'])
  // the sources, each once: Ziemian 2021 the fourth, its DOI a link
  const sources = info.locator('[data-source]')
  await expect(sources).toHaveCount(5)
  await expect(sources.nth(3)).toContainText('Ziemian S, Green C, Sourbron S')
  await expect(sources.nth(3).getByRole('link')).toHaveAttribute(
    'href',
    'https://doi.org/10.1002/nbm.4401',
  )
  await expect(info.locator('[data-parameter="r2* of ged in blood"] td').last()).toHaveText('model')
  await page.keyboard.press('Escape')
  await expect(info).toBeHidden()
})

test('an_old_store_says_not_recorded', async ({ page }) => {
  await open(page, '', 'field:ged@2', 'a.zarr')
  await page.getByRole('button', { name: 'About this run' }).click()
  const about = page.getByRole('dialog', { name: 'About this run' })
  await expect(about).toContainText('Not recorded')
  await expect(about.locator('section')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'about ged' }).click()
  await expect(page.getByRole('dialog', { name: 'about ged' })).toContainText('Not recorded')
  // the legend keeps the units of the store's arrays
  await expect(page.locator('.legend .heading')).toHaveText('ged (mM)')
})

test('a_damaged_section_of_the_record_says_not_recorded_and_the_others_show', async ({ page }) => {
  await open(page, '', 'field:ged@2', 'damaged.zarr')
  await page.getByRole('button', { name: 'About this run' }).click()
  const about = page.getByRole('dialog', { name: 'About this run' })
  await expect(about.locator('[data-section="Composition"]')).toContainText('Not recorded.')
  await expect(about.locator('[data-section="Engine"]')).toContainText('Not recorded.')
  await expect(about.locator('[data-section="Voxels"] dd').first()).toHaveText(
    '168\u202f000 (80 \u00d7 70 \u00d7 30)',
  )
  await expect(about.locator('[data-section="Run"] dt')).not.toHaveCount(0)
  await expect(about.locator('.section-missing')).toHaveCount(2)
})

test('the_info_opens_and_closes_from_the_keyboard', async ({ page }) => {
  await open(page, '', 'field:ged@2', 'recorded.zarr')
  const button = page.getByRole('button', { name: 'about ged' })
  const info = page.getByRole('dialog', { name: 'about ged' })
  for (const key of ['Enter', ' ']) {
    await button.focus()
    await page.keyboard.press(key)
    await expect(info).toBeVisible()
    await expect(button).toHaveAttribute('aria-expanded', 'true')
    // the popover takes the focus, so that it scrolls by the keyboard
    await expect(info).toBeFocused()
    await page.keyboard.press('Escape')
    await expect(info).toBeHidden()
    await expect(button).toBeFocused()
    await expect(button).toHaveAttribute('aria-expanded', 'false')
  }
})
