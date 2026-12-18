// The packed @voxstrata/wasm in Node, as a consumer installs it: the tarball of
// scripts/contract/pack-wasm.sh (its path in VOXSTRATA_WASM_TGZ) installed into a temporary
// project, whose script imports the package by its name, compiles the cell model of live/ with
// sbmlsim-core's compile.mjs and runs a live slab for two steps.
//
// Run: VOXSTRATA_WASM_TGZ=target/packages/voxstrata-wasm-<version>.tgz \
//        node --test wasm/js/test/packed.test.mjs
// Not part of `npm test` (the contract job of scripts/contract/build.sh runs it after packing).
// The install needs no registry: the package has no dependencies.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";

import { ROOT } from "./artifacts.mjs";

/** The consumer's script: imports @voxstrata/wasm by name and prints what it saw as JSON. */
const RUN = (artifactsUrl) => `
import { readFile } from "node:fs/promises";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createSimulation } from "@voxstrata/wasm";
import { createCompiler } from "@voxstrata/wasm/sbmlsim-core/compile.mjs";
import scene from "@voxstrata/wasm/live/slab.scene.json" with { type: "json" };
import demo from "@voxstrata/wasm/live/demo.study.json" with { type: "json" };
import { artifacts } from ${JSON.stringify(artifactsUrl)};

const file = (specifier) => fileURLToPath(import.meta.resolve(specifier));
const packageDir = dirname(file("@voxstrata/wasm/package.json"));
// The package's build record: its paths relative to the package.
const paths = artifacts(packageDir);
const sbml = await readFile(file("@voxstrata/wasm/live/spt_liver_cell.xml"), "utf8");
const compiler = await readFile(paths.SBMLSIM_COMPILER);

// The batched kernel of the cell model, compiled as a page compiles it.
const sbmlCompiler = await createCompiler({ compiler });
const kernel = sbmlCompiler.compileKernel(sbml, { driven: ["S_ext", "P_ext"] });

// The 150 um slab with the demo's study, for two steps of 15 s.
const study = { ...demo, time: { ...demo.time, end: 30.0, outputs: [0.0, 15.0, 30.0] } };
const sim = await createSimulation({
  voxstrata: await readFile(paths.VOXSTRATA_WASM),
  compiler,
  mathlib: await readFile(paths.SBMLSIM_MATHLIB),
  sbml,
  scene,
  study,
  memory: { maximumPages: 65536 },
});
const steps = [];
for (let index = sim.step(); index !== null; index = sim.step()) {
  const fields = {};
  for (const { id } of sim.meta.fields) {
    const values = sim.field(id);
    fields[id] = { length: values.length, finite: values.every(Number.isFinite) };
  }
  const protein = sim.cellValues("protein");
  steps.push({
    index,
    time: sim.time,
    fields,
    cells: { length: protein.length, finite: protein.every(Number.isFinite) },
  });
}
const result = {
  packageDir,
  paths,
  kernelBytes: kernel.wasm.length,
  kernelValid: WebAssembly.validate(kernel.wasm),
  dimension: sim.mesh.dimension,
  tetrahedra: sim.mesh.cells.length / 4,
  vertices: sim.mesh.vertices.length / 3,
  steps,
};
sim.free();
console.log(JSON.stringify(result));
`;

test("the_packed_wasm_runs_a_live_slab", { timeout: 900_000 }, () => {
  const tgz = process.env.VOXSTRATA_WASM_TGZ;
  assert.ok(
    tgz && existsSync(tgz),
    `VOXSTRATA_WASM_TGZ (${tgz}) is no file: give it the tarball of scripts/contract/pack-wasm.sh`,
  );
  const project = mkdtempSync(join(tmpdir(), "voxstrata-wasm-packed-"));
  try {
    writeFileSync(
      join(project, "package.json"),
      JSON.stringify({ name: "packed-smoke", private: true, type: "module" }),
    );
    execFileSync(
      "npm",
      [
        "install",
        "--prefer-offline",
        "--ignore-scripts",
        "--no-audit",
        "--no-fund",
        "--loglevel=error",
        resolve(tgz),
      ],
      { cwd: project, stdio: ["ignore", "inherit", "inherit"] },
    );
    const artifactsUrl = new URL("./artifacts.mjs", import.meta.url).href;
    writeFileSync(join(project, "run.mjs"), RUN(artifactsUrl));
    const stdout = execFileSync(process.execPath, ["run.mjs"], {
      cwd: project,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
      maxBuffer: 16 * 1024 * 1024,
    });
    const run = JSON.parse(stdout.trim().split("\n").at(-1));

    // The package as installed, with its files where its build record says.
    const packageDir = join(project, "node_modules", "@voxstrata", "wasm");
    assert.equal(run.packageDir, packageDir);
    assert.equal(run.paths.VOXSTRATA_WASM, join(packageDir, "voxstrata.wasm"));
    assert.equal(run.paths.SBMLSIM_COMPILER, join(packageDir, "sbmlsim-core", "compiler.wasm"));
    assert.equal(run.paths.SBMLSIM_MATHLIB, join(packageDir, "sbmlsim-core", "mathlib.wasm"));

    assert.ok(run.kernelBytes > 0 && run.kernelValid, "the compiled kernel is a valid module");

    // The 3D slab of 150 um (testdata/studies/lobules3d/slab.scene.json), stepped twice.
    assert.equal(run.dimension, 3);
    assert.equal(run.tetrahedra, 63974);
    assert.deepEqual(
      run.steps.map((s) => [s.index, s.time]),
      [
        [1, 15.0],
        [2, 30.0],
      ],
    );
    for (const step of run.steps) {
      assert.deepEqual(Object.keys(step.fields).sort(), ["P", "S"]);
      for (const [id, field] of Object.entries(step.fields)) {
        assert.equal(field.length, run.vertices, `field ${id} at step ${step.index}`);
        assert.ok(field.finite, `field ${id} finite at step ${step.index}`);
      }
      assert.equal(step.cells.length, run.tetrahedra);
      assert.ok(step.cells.finite, `the cells finite at step ${step.index}`);
    }
  } finally {
    rmSync(project, { recursive: true, force: true });
  }
});

/** The HCC inputs of the viewer's live mode: the files of its worker, by folder of the package. */
const HCC = {
  "live/hcc": [
    "4nM.study.json",
    "scene.json",
    "hcc_lenvatinib.xml",
    "composition.json",
  ].map((name) => [name, `testdata/studies/hcc_browser/${name}`]),
  "live/hcc/exclusive": [
    "4nM.study.json",
    "scene.json",
    "hcc_exclusive.xml",
    "composition.json",
  ].map((name) => [name, `testdata/studies/hcc_browser_exclusive/${name}`]),
};

test("the_hcc_inputs_are_packed", () => {
  const tgz = process.env.VOXSTRATA_WASM_TGZ;
  assert.ok(
    tgz && existsSync(tgz),
    `VOXSTRATA_WASM_TGZ (${tgz}) is no file: give it the tarball of scripts/contract/pack-wasm.sh`,
  );
  const listed = execFileSync("tar", ["-tzf", resolve(tgz)], { encoding: "utf8" }).split("\n");
  for (const [folder, files] of Object.entries(HCC)) {
    for (const [name, source] of files) {
      const entry = `package/${folder}/${name}`;
      assert.ok(listed.includes(entry), `${entry} is in the tarball`);
      const packed = execFileSync("tar", ["-xzOf", resolve(tgz), entry]);
      assert.ok(packed.equals(readFileSync(join(ROOT, source))), `${entry} is ${source}`);
    }
  }
});
