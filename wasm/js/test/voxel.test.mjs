// The same SBML, grid and output schedule as the native CPU reference below.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";

import { nodeSpawn } from "./node-worker.mjs";
import { createKernelPool, createVoxelSimulation } from "../voxstrata.mjs";
import { ROOT, readJson } from "./artifacts.mjs";

async function inputs() {
  const dir = "testdata/studies/hcc_browser";
  const scene = await readJson(`${dir}/scene.json`);
  scene.mesh.voxel_um = 300;
  const study = await readJson(`${dir}/4nM.study.json`);
  study.time.outputs = [0, 21600, 86400, 604800, 14515200];
  for (const profile of study.voxel.initial_states) {
    delete profile.radius_um;
    profile.semiaxes_um = [1000, 600, 300];
    profile.rotation_deg = [15, 30, 45];
  }
  return {
    scene,
    study,
    sbml: await readFile(join(ROOT, dir, "hcc_lenvatinib.xml"), "utf8"),
    voxstrata: await readFile(join(ROOT, "target/wasm/voxstrata.wasm")),
    compiler: await readFile(join(ROOT, "deps/install/sbmlsim-js/compiler.wasm")),
    mathlib: await readFile(join(ROOT, "deps/install/sbmlsim-js/mathlib.wasm")),
  };
}

test("rotated HCC seed, drug delivery and cell outputs agree with the native CPU", async () => {
  const options = await inputs();
  const sim = await createVoxelSimulation(options);
  // voxstrata run 4nM.study.json --device cpu --out native, using the
  // overrides in inputs(). Native float32 level 0 at (x,y,z) = (5,5,4):
  // drug, axial flux, sensitive, resistant, dead. The browser kernel uses
  // RODAS4 and the native voxel integrator uses Rodas3.
  const reference = [
    [0, 0, 0.103482679, 0.056517318, 0],
    [2.34453501e-6, 7.49316413e-8, 0.100721344, 0.056520745, 0.002808504],
    [2.99335238e-6, 8.61091323e-8, 0.088611417, 0.056471869, 0.014863411],
    [2.99577505e-6, 8.61422933e-8, 0.031127300, 0.056054350, 0.064241521],
    [2.99577505e-6, 8.61422933e-8, 2.10409e-14, 0.045933280, 0.000540976],
  ];
  try {
    assert.deepEqual([...sim.times], options.study.time.outputs);
    assert.deepEqual(sim.resolvedStudy().time.outputs, options.study.time.outputs);
    assert.equal(sim.buildInfo().cuda, false);
    assert.match(sim.buildInfo().rustc, /^rustc /);
    assert.throws(() => sim.field("lenvatinib"), /first output/);
    for (const [i, expected] of reference.entries()) {
      assert.equal(sim.step(), i);
      assert.equal(sim.time, options.study.time.outputs[i]);
      const cells = options.study.voxel.cell_outputs.map((id) => sim.cellValues(id));
      const actual = [sim.field("lenvatinib"), sim.flux("lenvatinib", 0), ...cells.slice(1, 4)];
      const tolerance = [3e-13, 1e-14, 1e-8, 1e-8, 1e-8];
      for (const [j, values] of actual.entries()) {
        assert.equal(values.length, 1000);
        assert.ok(Math.abs(values[455] - expected[j]) < tolerance[j], `output ${i}, array ${j}`);
      }
      for (let k = 0; k < 1000; k++) {
        assert.ok(Math.abs(cells.reduce((sum, values) => sum + values[k], 0) - 1) < 1e-12);
      }
      if (i === 0) {
        assert.deepEqual([...cells[1].keys()].filter((k) => cells[1][k] > 0), [
          356, 365, 366, 435, 444, 445, 446, 454, 455, 456, 464, 465, 466,
          533, 534, 535, 543, 544, 545, 553, 554, 555, 564, 633, 634, 643,
        ]);
        assert.ok(sim.property("vx").every((v) => v === 0.02));
        assert.equal(sim.property("pressure")[0], 57);
        assert.equal(sim.property("pressure")[999], 3);
      }
    }
    assert.equal(sim.step(), null);
  } finally {
    sim.free();
  }
  assert.throws(() => sim.step(), /freed/);
});

test("zero pressure drop gives pure diffusion and invalid voxel studies fail early", async () => {
  const options = await inputs();
  const { study, scene } = options;
  study.perfusion.boundaries[0].pressure = 0;
  study.voxel.cell_outputs.push("I_lvn");
  const sim = await createVoxelSimulation(options);
  try {
    sim.step();
    sim.step();
    assert.ok(sim.property("vx").every((v) => v === 0));
    assert.ok(sim.flux("lenvatinib", 0)[455] > 0);
    assert.ok(sim.flux("lenvatinib", 1).every((v) => v === 0));
    assert.ok(sim.field("lenvatinib")[455] < 2.34453501e-6);
    // The SBML assignment must read the final field, including the second
    // transport half-step, instead of the midpoint used to integrate cells.
    const c = sim.field("lenvatinib")[0];
    assert.ok(Math.abs(sim.cellValues("I_lvn")[0] - c / (c + 4e-6)) < 1e-12);
  } finally {
    sim.free();
  }
  scene.mesh.voxel_um = 3000 / 129;
  await assert.rejects(createVoxelSimulation(options), /128 voxels/);
  scene.mesh.voxel_um = 300;
  study.fields[0].decay = 1;
  await assert.rejects(createVoxelSimulation(options), /decay/);
  study.fields[0].decay = 0;
  const phi = study.cells.parameters.find((p) => p.id === "phi_ext");
  phi.value = 0.25;
  await assert.rejects(createVoxelSimulation(options), /porosity/);
  phi.value = 0.2;
  study.cells.parameters.push({ id: "f_sensitive", value: 0.0123 });
  await assert.rejects(createVoxelSimulation(options), /settable SBML parameter/);
  study.cells.parameters.pop();
  study.voxel.initial_states[0].id = "kg_tumor";
  await assert.rejects(createVoxelSimulation(options), /dimensionless parameter/);
});


test("an exclusive grid is capped by its voxels in total", async () => {
  const dir = "testdata/studies/hcc_browser_exclusive";
  const { voxstrata, compiler, mathlib } = await inputs();
  const scene = await readJson(`${dir}/scene.json`);
  const study = await readJson(`${dir}/4nM.study.json`);
  const sbml = await readFile(join(ROOT, dir, "hcc_exclusive.xml"), "utf8");
  // 100^3 voxels, each axis within the 128 of the continuous model.
  scene.mesh.voxel_um = 30;
  await assert.rejects(
    createVoxelSimulation({ scene, study, sbml, voxstrata, compiler, mathlib }),
    /729000 voxels in total/,
  );
});

test("pooled voxel cells match one thread bit for bit within the WASM cap", async () => {
  const options = await inputs();
  const memory = { maximumPages: 1024 };
  const pool = await createKernelPool({ workers: 1, minPoints: 1, chunk: 1, spawn: nodeSpawn() });
  let local, parallel;
  try {
    local = await createVoxelSimulation({ ...options, memory });
    parallel = await createVoxelSimulation({ ...options, memory, pool });
    // The rotated seed spans x = 3..6, with a second group on each such plane.
    assert.equal(parallel.groupedCells, 14);
    while (local.step() !== null) {
      assert.notEqual(parallel.step(), null);
      assert.equal(parallel.time, local.time);
      for (const id of options.study.voxel.cell_outputs) {
        assert.deepEqual(parallel.cellValues(id), local.cellValues(id));
      }
      assert.deepEqual(parallel.field("lenvatinib"), local.field("lenvatinib"));
      assert.ok(parallel.memoryBytes > 0 && parallel.memoryBytes <= memory.maximumPages * 65536);
    }
    assert.equal(parallel.step(), null);
    const stats = pool.stats();
    assert.ok(stats.pooled > 0);
    assert.equal(stats.local, 0);
    assert.equal(stats.points, stats.pooled * parallel.groupedCells);
  } finally {
    local?.free();
    parallel?.free();
    pool.terminate();
  }
  await assert.rejects(createVoxelSimulation({ ...options, memory: { maximumPages: 1 } }), /maximumPages/);
});

async function exclusiveInputs() {
  const dir = "testdata/studies/hcc_browser_exclusive";
  const { voxstrata, compiler, mathlib } = await inputs();
  const scene = await readJson(`${dir}/scene.json`);
  const study = await readJson(`${dir}/4nM.study.json`);
  const sbml = await readFile(join(ROOT, dir, "hcc_exclusive.xml"), "utf8");
  return { scene, study, sbml, voxstrata, compiler, mathlib };
}

test("SBML death and clearance agree with the native exclusive transport reference", async () => {
  const options = await exclusiveInputs();
  const { study, scene } = options;
  scene.mesh.voxel_um = 500;
  Object.assign(study.voxel.exclusive, {
    rotation_deg: [0, 0, 0],
    semiaxes_um: [600, 600, 600],
    tumor_fraction: 1,
    resistant_fraction: 0,
  });
  // Force the transition sequence of voxel-core's exclusive_clearance_reference
  // with the actual SBML hazard integrals. Timing within a tick does not
  // change its end-of-tick mobile volumes.
  for (const p of study.cells.parameters) {
    if (p.id === "kg_tumor") p.value = 0;
    if (p.id === "kd_tumor" || p.id === "k_clear_tumor") p.value = 100;
  }
  study.time.end = 7200;
  study.time.outputs = [0, 3600, 7200];
  const sim = await createVoxelSimulation(options);
  try {
    assert.equal(sim.groupedCells, 216);
    assert.equal(sim.step(), 0);
    assert.equal(sim.cellValues("state")[86], 1);
    assert.deepEqual(sim.events(), []);
    assert.equal(sim.step(), 1);
    assert.equal(sim.events().length, 8);
    assert.ok(sim.events().every((e) => e.time > 0 && e.time < 3600 && e.appliedS === 3600));
    assert.equal(sim.cellValues("state")[86], 3);
    assert.equal(sim.cellValues("phi_debris")[86], 0.8);
    assert.equal(sim.cellValues("phi_mobile")[86], 0.2);
    assert.equal(sim.step(), 2);
    assert.equal(sim.events().length, 8);
    assert.ok(sim.events().every((e) => e.from === 3 && e.to === 4 && e.cellId === 0));
    assert.equal(sim.cellValues("state")[86], 4);
    assert.equal(sim.cellValues("phi_mobile")[86], 1);
    assert.equal(sim.cellValues("phi_cells")[86], 0);
    assert.equal(sim.cellValues("phi_debris")[86], 0);
    assert.equal(sim.cellValues("f_voxel_liver")[86], 0);
    assert.equal(sim.cellValues("f_voxel_vacant")[86], 0.8);
    assert.equal(sim.balance().debrisCleared, 8e8);
    assert.equal(sim.balance().fluidStored, 6.2e9);
    assert.ok(Math.abs(sim.balance().fluidResidual) < 1e-4);
    assert.ok(Math.abs(sim.balance().soluteResidual) < 1e-6);
    assert.ok(Math.abs(sim.field("lenvatinib")[86] - 1.997982927152183e-6) < 1e-16);
    assert.ok(Math.abs(sim.property("pressure")[86] + 36.18597645692361) < 1e-9);
    assert.ok(Math.abs(sim.property("vy")[86] - 0.0353650317334288) < 1e-10);
    assert.ok(Math.abs(sim.flux("lenvatinib", 0)[86] - 2.565858115057944e-7) < 1e-16);
  } finally {
    sim.free();
  }
});

test("exclusive history depends on seed and physical steps, independent of snapshots and workers", async () => {
  const options = await exclusiveInputs();
  const { study, scene } = options;
  scene.mesh.voxel_um = 300;
  study.voxel.exclusive.tumor_fraction = 1;
  study.time.end = 86400;
  async function run(outputs, pool = null) {
    study.time.outputs = outputs;
    const sim = await createVoxelSimulation({ ...options, pool });
    try {
      const events = [];
      while (sim.step() !== null) events.push(...sim.events());
      const state = sim.cellValues("state");
      const clone = sim.cellValues("clone");
      const mobile = sim.cellValues("phi_mobile");
      const cells = sim.cellValues("phi_cells");
      const debris = sim.cellValues("phi_debris");
      for (let i = 0; i < state.length; ++i) {
        assert.equal(mobile[i] + cells[i] + debris[i], 1);
        assert.equal(clone[i] === 0, state[i] === 0 || state[i] === 4);
      }
      return { events, state, clone, mobile, drug: sim.field("lenvatinib"), budget: sim.balance() };
    } finally {
      sim.free();
    }
  }
  const sparse = await run([0, 86400]);
  assert.ok(sparse.events.length > 0);
  const pool = await createKernelPool({ workers: 1, minPoints: 1, chunk: 1, spawn: nodeSpawn() });
  try {
    assert.deepEqual(await run([0, 3600, 21600, 86400], pool), sparse);
    assert.equal(pool.stats().pooled, 24);
  } finally {
    pool.terminate();
  }
  study.voxel.exclusive.seed++;
  assert.notDeepEqual((await run([0, 86400])).events, sparse.events);
  await assert.rejects(run([0, 225, 86400]), /aligned/);
});
