// The coarse levels of a voxel image in the browser build against those the native writer puts
// in the store of `voxstrata run`, and the grids the build accepts.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { zstdDecompressSync } from "node:zlib";
import { test } from "node:test";

import { createVoxelSimulation } from "../voxstrata.mjs";
import { ROOT, artifacts, readJson } from "./artifacts.mjs";

const DIR = "testdata/studies/hcc_browser";

async function inputs(voxelUm) {
  const scene = await readJson(`${DIR}/scene.json`);
  scene.mesh.voxel_um = voxelUm;
  const study = await readJson(`${DIR}/4nM.study.json`);
  study.time.end = 3600;
  study.time.outputs = [0, 3600];
  // A field which is not zero, so that the levels are not trivially equal.
  study.fields[0].initial = 0.1234567;
  const a = artifacts();
  return {
    scene,
    study,
    sbml: await readFile(join(ROOT, DIR, "hcc_lenvatinib.xml"), "utf8"),
    voxstrata: await readFile(a.VOXSTRATA_WASM),
    compiler: await readFile(a.SBMLSIM_COMPILER),
    mathlib: await readFile(a.SBMLSIM_MATHLIB),
  };
}

/**
 * Level `level` of the array `path` of the Zarr v3 store `store` at time index `time`, as the native
 * writer shards it: one shard holds the level, its chunks of 64^3 voxels in C order, each zstd.
 */
function readLevel(store, path, level, dims, time = 0) {
  const [nx, ny, nz] = dims;
  const meta = JSON.parse(readFileSync(join(store, path, String(level), "zarr.json"), "utf8"));
  assert.deepEqual(meta.shape.slice(1), [nz, ny, nx]);
  const [shardT, sz, sy, sx] = meta.chunk_grid.configuration.chunk_shape;
  assert.equal(shardT, 1);
  const inner = meta.codecs[0].configuration.chunk_shape;
  assert.deepEqual(inner.slice(1), [64, 64, 64]);
  const shard = readFileSync(join(store, path, String(level), "c", String(time), "0", "0", "0"));
  const perAxis = [sz / 64, sy / 64, sx / 64];
  const count = perAxis[0] * perAxis[1] * perAxis[2];
  // The index closes the shard: (offset, length) of each chunk as u64, then a crc32c.
  const index = shard.subarray(shard.length - (16 * count + 4), shard.length - 4);
  const out = new Float32Array(nx * ny * nz);
  for (let c = 0; c < count; c++) {
    const offset = Number(index.readBigUInt64LE(16 * c));
    const length = Number(index.readBigUInt64LE(16 * c + 8));
    // A chunk of the fill value alone is not stored, and these images fill with NaN, but a
    // missing chunk reads here as 0, as `out` is made: the images compared have no such chunk,
    // and a difference would show as a mismatch.
    if (offset === 2 ** 64 - 1 || length === 0) {
      continue;
    }
    const raw = zstdDecompressSync(shard.subarray(offset, offset + length));
    const chunk = new Float32Array(raw.buffer.slice(raw.byteOffset, raw.byteOffset + raw.length));
    const [cz, cy, cx] = [Math.floor(c / (perAxis[1] * perAxis[2])), Math.floor(c / perAxis[2]) % perAxis[1], c % perAxis[2]];
    for (let z = 0; z < 64; z++)
      for (let y = 0; y < 64; y++)
        for (let x = 0; x < 64; x++) {
          const [X, Y, Z] = [64 * cx + x, 64 * cy + y, 64 * cz + z];
          if (X < nx && Y < ny && Z < nz) out[X + nx * (Y + ny * Z)] = chunk[x + 64 * (y + 64 * z)];
        }
  }
  return out;
}

test("levels_of_a_one_chunk_grid_are_none", async () => {
  const options = await inputs(150);
  const sim = await createVoxelSimulation(options);
  try {
    sim.step();
    assert.deepEqual(sim.levels("lenvatinib"), []);
    assert.deepEqual(sim.levels("f_voxel_liver"), []);
  } finally {
    sim.free();
  }
});

test("levels_match_the_native_store", { timeout: 600_000 }, async () => {
  const native = artifacts().VOXSTRATA_NATIVE;
  assert.ok(native, "run scripts/wasm/build.sh");
  // 75 voxels of 40 um along each axis: two levels, 38 voxels at the coarsest.
  const options = await inputs(40);
  const dir = mkdtempSync(join(tmpdir(), "voxstrata-levels-"));
  try {
    const study = join(dir, "4nM.study.json");
    writeFileSync(study, JSON.stringify(options.study));
    writeFileSync(join(dir, "scene.json"), JSON.stringify(options.scene));
    cpSync(join(ROOT, DIR, "hcc_lenvatinib.xml"), join(dir, "hcc_lenvatinib.xml"));
    const out = join(dir, "out");
    mkdirSync(out);
    const run = spawnSync(
      native,
      ["run", study, "--out", out, "--device", "cpu", "--threads", "4"],
      { encoding: "utf8", timeout: 540_000, env: { ...process.env, HWLOC_COMPONENTS: "-gl" } },
    );
    assert.equal(run.status, 0, `${run.stderr}`);
    const store = join(out, "result.zarr");

    const sim = await createVoxelSimulation(options);
    try {
      // The field, weighted by its blood volume, and cell outputs, which are not uniform. At
      // output 0 the images are the initial state, the same bits natively and here; after
      // transport the native implicit solve and the channel's agree only to rounding.
      for (const time of [0, 1]) {
        assert.equal(sim.step(), time);
        const images = [
          ["lenvatinib", "lenvatinib", sim.field("lenvatinib")],
          ["f_voxel_sensitive", "cells.f_voxel_sensitive", sim.cellValues("f_voxel_sensitive")],
          ["f_voxel_ext", "cells.f_voxel_ext", sim.cellValues("f_voxel_ext")],
        ];
        for (const [id, name, values] of images) {
          const what = `${id} at output ${time}`;
          const levels = sim.levels(id);
          assert.deepEqual(levels.map((l) => l.dims), [[38, 38, 38]], what);
          const path = `fields/${name}`;
          const level0 = readLevel(store, path, 0, [75, 75, 75], time);
          const level1 = readLevel(store, path, 1, [38, 38, 38], time);
          assert.equal(levels[0].values.length, level1.length);
          if (time === 0) {
            assert.ok(level0.every((v, n) => v === Math.fround(values[n])), `${what}: level 0`);
            assert.deepEqual(
              [...new Uint32Array(levels[0].values.buffer)],
              [...new Uint32Array(level1.buffer)],
              `${what}: level 1, bit for bit`,
            );
            assert.ok(new Set(level1).size > 1 || id !== "f_voxel_sensitive", `${what}: uniform`);
          } else {
            levels[0].values.forEach((v, n) => {
              assert.ok(Math.abs(v - level1[n]) <= 1e-5 * Math.abs(level1[n]) + 1e-12, `${what}: ${n}`);
            });
          }
        }
      }
    } finally {
      sim.free();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a_grid_of_129_voxels_is_refused_and_75_accepted", async () => {
  const options = await inputs(3000 / 129);
  await assert.rejects(createVoxelSimulation(options), /128 voxels/);
  const sim = await createVoxelSimulation(await inputs(3000 / 75));
  sim.free();
});

async function exclusiveInputs(voxelUm) {
  const dir = "testdata/studies/hcc_browser_exclusive";
  const { voxstrata, compiler, mathlib } = await inputs(40);
  const scene = await readJson(`${dir}/scene.json`);
  scene.mesh.voxel_um = voxelUm;
  const study = await readJson(`${dir}/4nM.study.json`);
  const sbml = await readFile(join(ROOT, dir, "hcc_exclusive.xml"), "utf8");
  return { scene, study, sbml, voxstrata, compiler, mathlib };
}

test("the_levels_of_an_exclusive_grid_are_none_in_one_chunk_and_refused_above", async () => {
  // 20 voxels per axis, the viewer's default: one chunk.
  const small = await createVoxelSimulation(await exclusiveInputs(150));
  try {
    assert.throws(() => small.levels("lenvatinib"), /first output/);
    small.step();
    assert.deepEqual(small.levels("lenvatinib"), []);
    assert.throws(() => small.levels("no_such_output"), /unknown/);
  } finally {
    small.free();
  }
  // 75 voxels per axis: coarse levels, which the exclusive model has no weights for.
  const large = await createVoxelSimulation(await exclusiveInputs(40));
  try {
    large.step();
    assert.throws(() => large.levels("lenvatinib"), /coarse levels of the exclusive model/);
  } finally {
    large.free();
  }
});
