// The type test of @voxstrata/contract, compiled by `tsc --noEmit -p .` in the package as
// scripts/contract/pack-contract.sh stages it (dist built, golden copied in). It imports the
// package by its own name, so the exports of package.json are what it resolves.
import type {
  FeatureCollection,
  ImageInfo,
  ResultMeta,
  RunInfo,
  Scene,
  Study,
  Summary,
  VoxelResultMeta,
  VoxelSummary,
} from '@voxstrata/contract';
import {
  FORMATS,
  POLYGONS,
  RESULT_FEM,
  RESULT_VOXEL,
  SCENE,
  STUDY,
  VOXEL_SUMMARY,
} from '@voxstrata/contract';
import voxelVessels from '@voxstrata/contract/golden/voxel-vessels/result.zarr/zarr.json' with {
  type: 'json',
};
// The same attributes as an object literal typed VoxelResultMeta, written by pack-contract.sh:
// its literal types (the contract, the devices) and no key the type does not name are checked
// there.
import { voxelVesselsMeta } from './golden.generated.js';

/** A type with every string literal widened to string, as TypeScript types an imported JSON. */
type Widened<T> = T extends string
  ? string
  : T extends (infer U)[]
    ? Widened<U>[]
    : T extends object
      ? { [K in keyof T]: Widened<T[K]> }
      : T;

// The voxel store of the golden set is a VoxelResultMeta: its JSON, read through the package's
// export golden/*, has the type's keys and value types, and its literal is the type.
const json: Widened<VoxelResultMeta> = voxelVessels.attributes.voxstrata;
const meta: VoxelResultMeta = voxelVesselsMeta;

// The format constants are their literal strings, not any string.
const voxel: typeof RESULT_VOXEL = 'result/5';
// @ts-expect-error: an older voxel format is not RESULT_VOXEL
const voxelOld: typeof RESULT_VOXEL = 'result/3';
const fem: typeof RESULT_FEM = 'result/4';
// @ts-expect-error: an older FEM format is not RESULT_FEM
const femOld: typeof RESULT_FEM = 'result/2';
const others: ['scene/1', 'study/1', 'polygons/1', 'voxel-summary/2'] = [
  SCENE,
  STUDY,
  POLYGONS,
  VOXEL_SUMMARY,
];
FORMATS satisfies readonly string[];
const formats: readonly (typeof FORMATS)[number][] = [RESULT_FEM, RESULT_VOXEL, ...others];

// Every root type is exported.
type Roots = [
  FeatureCollection,
  ImageInfo,
  ResultMeta,
  RunInfo,
  Scene,
  Study,
  Summary,
  VoxelResultMeta,
  VoxelSummary,
];

export type { Roots };
export { fem, femOld, formats, json, meta, voxel, voxelOld };
