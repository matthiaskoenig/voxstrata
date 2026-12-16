// Reproduce one exclusive HCC realization from the generated study and SBML.
// Usage: node scripts/examples/hcc_exclusive_report.mjs <input folder> <report folder>
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { resolve, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createVoxelSimulation } from "../../wasm/js/voxstrata.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
if (process.argv.length !== 4) throw new Error("give input and report folders");
const input = resolve(process.argv[2]);
const output = resolve(process.argv[3]);
const bytes = (path) => readFile(join(root, path));
const sceneBytes = await readFile(join(input, "scene.json"));
const studyBytes = await readFile(join(input, "4nM.study.json"));
const scene = JSON.parse(sceneBytes);
const study = JSON.parse(studyBytes);
const sbmlBytes = await readFile(join(input, study.cells.model));
const wasm = await bytes("target/wasm/voxstrata.wasm");
const sim = await createVoxelSimulation({
  voxstrata: wasm,
  compiler: await bytes("deps/install/sbmlsim-js/compiler.wasm"),
  mathlib: await bytes("deps/install/sbmlsim-js/mathlib.wasm"),
  sbml: sbmlBytes.toString(),
  scene,
  study,
});
const rows = [];
const events = [];
const start = performance.now();
const phaseNames = ["liver", "sensitive", "resistant", "dead", "ext", "vacant"];
try {
  while (sim.step() !== null) {
    const state = sim.cellValues("state");
    const counts = [0, 0, 0, 0, 0];
    for (const code of state) {
      if (!Number.isInteger(code) || code < 0 || code > 4)
        throw new Error("invalid state");
      counts[code]++;
    }
    const volumes = {};
    for (const name of phaseNames) {
      const values = sim.cellValues("f_voxel_" + name);
      volumes[name + "_mm3"] =
        (values.reduce((a, b) => a + b, 0) * scene.mesh.voxel_um ** 3) / 1e9;
    }
    const current = sim.events();
    events.push(...current);
    rows.push({
      day: sim.time / 86400,
      ...volumes,
      viable_mm3: volumes.sensitive_mm3 + volumes.resistant_mm3,
      counts,
      events: current.length,
      balance: sim.balance(),
    });
  }
  await mkdir(output, { recursive: true });
  const hash = (v) => createHash("sha256").update(v).digest("hex");
  await writeFile(
    join(output, "reference.json"),
    JSON.stringify(
      {
        engine: sim.buildInfo(),
        threads: 1,
        seconds: (performance.now() - start) / 1000,
        scene,
        study,
        hashes: {
          scene: hash(sceneBytes),
          study: hash(studyBytes),
          sbml: hash(sbmlBytes),
          wasm: hash(wasm),
          compiler: hash(await bytes("deps/install/sbmlsim-js/compiler.wasm")),
          mathlib: hash(await bytes("deps/install/sbmlsim-js/mathlib.wasm")),
          host: hash(await bytes("wasm/js/voxstrata.mjs")),
        },
        rows,
        events,
      },
      null,
      2,
    ) + "\n",
  );
  const columns = ["day", ...phaseNames.map((n) => n + "_mm3"), "viable_mm3"];
  await writeFile(
    join(output, "timecourses.csv"),
    columns.join(",") +
      "\n" +
      rows.map((row) => columns.map((c) => row[c]).join(",")).join("\n") +
      "\n",
  );
  console.log(
    JSON.stringify({
      outputs: rows.length,
      final: rows.at(-1),
      events: events.length,
    }),
  );
} finally {
  sim.free();
}
