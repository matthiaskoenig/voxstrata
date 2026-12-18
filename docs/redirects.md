# Moved pages

The viewer, its pages and its demos moved to their own repository,
[matthiaskoenig/voxstrata-viewer](https://github.com/matthiaskoenig/voxstrata-viewer), and their own
site, [matthiaskoenig.github.io/voxstrata-viewer](https://matthiaskoenig.github.io/voxstrata-viewer/).
Each of their old pages on this site is a redirect to its new address, which keeps the query and
the fragment of the old one (`?store=`, `?time=`, `#token=` and the others). The redirect pages are
markdown files of `docs/` with the template `overrides/redirect.html` and the new address in their
front matter.

| Old page | New page |
|---|---|
| `viewer/` | [voxstrata-viewer/](https://matthiaskoenig.github.io/voxstrata-viewer/) |
| `viewer/app/` | [voxstrata-viewer/showcase/app/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/app/) |
| `viewer/app3d/` | [voxstrata-viewer/showcase/app3d/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/app3d/) |
| `viewer/vessels/` | [voxstrata-viewer/showcase/vessels/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/vessels/) |
| `viewer/voxel/` | [voxstrata-viewer/showcase/voxel/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/voxel/) |
| `demo/` | [voxstrata-viewer/showcase/lobule-demo/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/lobule-demo/) |
| `demo/lobule/` | [voxstrata-viewer/showcase/lobule/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/lobule/) |
| `demo/hcc/` | [voxstrata-viewer/showcase/hcc/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/hcc/) |
| `hcc-demo/` | [voxstrata-viewer/showcase/hcc-demo/](https://matthiaskoenig.github.io/voxstrata-viewer/showcase/hcc-demo/) |
| `results/2026-12-viewer-3d-benchmark/` | [voxstrata-viewer/results/2026-12-viewer-3d-benchmark/](https://matthiaskoenig.github.io/voxstrata-viewer/results/2026-12-viewer-3d-benchmark/) |
| `results/2026-12-lobule-3d-viewer/` | [voxstrata-viewer/results/2026-12-lobule-3d-viewer/](https://matthiaskoenig.github.io/voxstrata-viewer/results/2026-12-lobule-3d-viewer/) |

The example stores beside the old pages (`viewer/app/example/result.zarr` and the others) are not
redirected: the viewer's site has its own, from the release's showcase.
