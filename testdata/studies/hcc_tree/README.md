# Vascular HCC example

Generated with voxstrata-models at a8642d50bc57f33ee8d44cfc27c2e9a96688a42b:

```bash
python -m voxstrata_models.studies.hcc_vascular OUTPUT --vessels testdata/studies/vessels/Rectangle_quad_10
```

The self-contained set 10 geometry is a 100 x 100 x 20 mm box at 1 mm spacing
(200,000 voxels). The dense initial tumor is an ellipsoid centered at
(50, 50, 10) mm with semiaxes (10, 8, 6) mm aligned with the grid axes,
with a central resistant clone and healthy liver outside it. Pure lumen is
excluded; partial voxels use their actual tissue volume.

The 0 nM and 4 nM cases supply lenvatinib continuously at arterial and portal
roots. Perfusion uses the existing calibrated tree conductances. The transported
blood volume and vascular flow are fixed; clearance-created interstitial fluid
is a separate phase without drug transport or pressure feedback in this first
example. The illustrative tumor kinetics are not an HCC calibration.

`4nM-loading.study.json`, generated with the loading helper added in model commit
2cc0b9b6b720095e07ffc225678d490cb92ba3b1, resolves the first 300 s with 0.25 s
transport steps and 0.5 s event intervals. It is a separate loading run, rather
than a continuation of either chronic course.

The physical event interval is one hour, transport uses half-hour steps, and the
28-day course saves the initial state, 1 h, 6 h and each day. CUDA runs use double
precision. Exact exclusive identities and lineage are written as native sidecars;
`scripts/examples/hcc_tree_report.py` derives viewer fields and reports from them.
