// The types and the format constants of @voxstrata/contract, generated from the JSON schemas of
// voxstrata (schemas/*.schema.json, written by `cargo run -p contracts --example write-schemas`).
//
// Usage: node build.mjs <schemas dir> <out dir>
//
// Writes into <out dir>:
// - types/<stem>.d.ts per schema <stem>.schema.json: json-schema-to-typescript's `compile`
//   with additionalProperties false (a key the schema does not name is a type error), its root
//   type named by the schema's title;
// - index.d.ts: every root type by name, every module as a namespace named by its stem in camel
//   case (`result5.BatchRuntime`; the schemas share the names of some definitions, so the modules
//   are not re-exported flat), and the format constants;
// - index.js: the format constants, each the `const` of its schema's property `version`,
//   `contract` or `format`, and FORMATS, all of them.
//
// A schema without a title, two schemas with one title, a schema with a format whose title has no
// constant below, or a constant whose schema is missing fails the build (exit 1). The types, the
// index and nothing else of <out dir> are replaced.
import { mkdir, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { compile } from 'json-schema-to-typescript';

// The constant of each format, by the title of its schema, in the order of FORMATS. The title
// stays when a format's version changes (result/4 to result/6), so the constant follows it.
const CONSTANTS = [
  ['ResultMeta', 'RESULT_FEM'],
  ['VoxelResultMeta', 'RESULT_VOXEL'],
  ['Scene', 'SCENE'],
  ['Study', 'STUDY'],
  ['Model', 'MODEL'],
  ['GeometryAttrs', 'GEOMETRY'],
  ['RoiSpec', 'ROI'],
  ['FeatureCollection', 'POLYGONS'],
  ['VoxelSummary', 'VOXEL_SUMMARY'],
  ['ServeMessage', 'SERVE'],
];
const SUFFIX = '.schema.json';
const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

function fail(message) {
  console.error(`build.mjs: ${message}`);
  process.exit(1);
}

function camel(stem) {
  return stem.replace(/[-_.]+([a-z0-9])/g, (_, c) => c.toUpperCase());
}

/**
 * The format a schema declares: the `const` of its property `version`, `contract` or `format`,
 * or its `x-format` (of a schema of messages, which has no such property).
 */
function formatOf(schema) {
  if (typeof schema['x-format'] === 'string') return schema['x-format'];
  const properties = schema.properties ?? {};
  for (const key of ['version', 'contract', 'format']) {
    const value = properties[key]?.const;
    if (typeof value === 'string') return value;
  }
  return undefined;
}

if (process.argv.length !== 4) {
  console.error('usage: node build.mjs <schemas dir> <out dir>');
  process.exit(2);
}
const [schemasDir, outDir] = process.argv.slice(2).map((p) => path.resolve(p));

const files = (await readdir(schemasDir)).filter((f) => f.endsWith(SUFFIX)).sort();
if (files.length === 0) fail(`${schemasDir}: no *${SUFFIX}`);

const modules = [];
const titles = new Map();
for (const file of files) {
  const schema = JSON.parse(await readFile(path.join(schemasDir, file), 'utf8'));
  const stem = file.slice(0, -SUFFIX.length);
  const title = schema.title;
  if (typeof title !== 'string' || !IDENTIFIER.test(title)) {
    fail(`${file}: the title ${JSON.stringify(title)} is no type name`);
  }
  if (titles.has(title)) fail(`${file} and ${titles.get(title)} have one title, ${title}`);
  titles.set(title, file);
  const types = await compile(schema, title, {
    additionalProperties: false,
    bannerComment: `// generated from ${file} by build.mjs`,
    cwd: schemasDir,
    strictIndexSignatures: true,
  });
  if (!new RegExp(`^export (interface|type) ${title}\\b`, 'm').test(types)) {
    fail(`${file}: json-schema-to-typescript named no root type ${title}`);
  }
  modules.push({ file, stem, title, types, format: formatOf(schema) });
}

const constants = [];
const named = new Map(CONSTANTS);
for (const { file, title, format } of modules) {
  if (format !== undefined && !named.has(title)) {
    fail(`${file} declares the format ${format}, but its title ${title} has no constant`);
  }
}
for (const [title, name] of CONSTANTS) {
  const module = modules.find((m) => m.title === title);
  if (module === undefined) fail(`no schema has the title ${title} (the constant ${name})`);
  if (module.format === undefined) fail(`${module.file} declares no format (the constant ${name})`);
  constants.push({ name, format: module.format });
}

await rm(path.join(outDir, 'types'), { recursive: true, force: true });
await mkdir(path.join(outDir, 'types'), { recursive: true });
for (const { stem, types } of modules) {
  await writeFile(path.join(outDir, 'types', `${stem}.d.ts`), types);
}

const banner = `// generated from the schemas of voxstrata by build.mjs`;
const literal = (s) => `'${s}'`;
const names = constants.map((c) => c.name);
const declarations = [
  banner,
  '',
  ...modules.map((m) => `export type { ${m.title} } from './types/${m.stem}.js';`),
  '',
  ...modules.map((m) => `export type * as ${camel(m.stem)} from './types/${m.stem}.js';`),
  '',
  ...constants.map((c) => `export declare const ${c.name}: ${literal(c.format)};`),
  `export declare const FORMATS: readonly [${constants.map((c) => literal(c.format)).join(', ')}];`,
  '',
].join('\n');
const values = [
  banner,
  '',
  ...constants.map((c) => `export const ${c.name} = ${literal(c.format)};`),
  `export const FORMATS = Object.freeze([${names.join(', ')}]);`,
  '',
].join('\n');
await writeFile(path.join(outDir, 'index.d.ts'), declarations);
await writeFile(path.join(outDir, 'index.js'), values);
console.log(
  `${outDir}: ${modules.length} type modules, formats ${constants.map((c) => c.format).join(', ')}`,
);
