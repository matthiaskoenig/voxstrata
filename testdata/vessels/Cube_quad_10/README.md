# Cube_quad_10

A small vessel set of the Julia tree generator (VascularTrees; the commit and the run are in
`graphs/build_info.toml`, tables `[git]` and `[run]`), copied on 2026-12-17 from

- `/data/koeniglab/vascular_trees/julia/Cube_quad_10`: `graphs/` (the Arrow files A, B, P, V, T
  and `build_info.toml`), `pressure.vtu` and `pressure_volume.vti`.
- `/data/koeniglab/vascular_trees/julia/Cube_quad_100000/cube_1.5L.ply`: the hull. It comes from
  the set of 100000 and is the same cube for every set.

The layout is the one the generator writes: the Arrow files and the build record in `graphs/`,
the pressure files and the hull at the root. The recorded hashes in `build_info.toml` match the
files.
