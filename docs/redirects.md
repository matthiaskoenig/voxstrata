# Moved pages

The viewer of results and the demos in the browser, once pages of this site, are
[Voxstrata Studio](https://github.com/matthiaskoenig/voxstrata-studio) now, a project of its own
whose web application is at
[matthiaskoenig.github.io/voxstrata-studio](https://matthiaskoenig.github.io/voxstrata-studio/).
Each of their old pages on this site is a redirect to Studio's page with the link of the same
view. The redirect pages are markdown files of `docs/` with the template `overrides/redirect.html`
and the new address in their front matter.

| Old page | Studio's link |
|---|---|
| `viewer/` | [`voxstrata-studio/`](https://matthiaskoenig.github.io/voxstrata-studio/) |
| `viewer/app/` | [`voxstrata-studio/?store=<2D example>`](https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/lobule-2d/result.zarr) |
| `viewer/app3d/` | [`voxstrata-studio/?store=<3D example>&p1.view=3d`](https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/lobule-3d/result.zarr&p1.view=3d) |
| `viewer/vessels/` | [`voxstrata-studio/?store=<vessel example>&p1.view=3d&p1.var=cells.SI&time=300`](https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/vessels-ged/result.zarr&p1.view=3d&p1.var=cells.SI&time=300) |
| `viewer/voxel/` | [`voxstrata-studio/?store=<voxel example>`](https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/voxel-bile-1000um/result.zarr) |
| `demo/` | [`voxstrata-studio/?scene=lobule2d`](https://matthiaskoenig.github.io/voxstrata-studio/?scene=lobule2d) |
| `demo/lobule/` | [`voxstrata-studio/?scene=lobule2d`](https://matthiaskoenig.github.io/voxstrata-studio/?scene=lobule2d) |
| `demo/hcc/` | [`voxstrata-studio/?scene=hcc`](https://matthiaskoenig.github.io/voxstrata-studio/?scene=hcc) |
| `hcc-demo/` | [`voxstrata-studio/?scene=hcc`](https://matthiaskoenig.github.io/voxstrata-studio/?scene=hcc) |

The example stores are those of Studio's site: `<2D example>` is
`https://matthiaskoenig.github.io/voxstrata-studio/examples/lobule-2d/result.zarr`, and the others
are `lobule-3d`, `vessels-ged` and `voxel-bile-1000um` in its place. The example stores beside the
old pages (`viewer/app/example/result.zarr` and the others) are not redirected.

A redirect keeps the query and the fragment of the old address, after the link's own. Studio's
link has its own names
([Studio's link](https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md)): of
an old address it takes those it knows (`store`, `time`, `pins`, `slice`, `#token=`), where a name
given twice takes its last value, and says and leaves out the others (`vars`, `view`, `mode`).

Between the two, the pages were those of voxstrata-viewer, a web viewer in TypeScript which is
retired: its repository is archived, and Studio replaces it. The two results that measured it,
which had moved to its site, are pages of this site again:
[the 3D renderer benchmark](results/2026-12-viewer-3d-benchmark.md) and
[the 3D viewer and the browser slab](results/2026-12-lobule-3d-viewer.md).
