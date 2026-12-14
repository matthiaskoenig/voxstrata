// Smoke test of Mmg's 3D library in the wasm32-wasip1 build (scripts/deps/build-wasi.sh): the
// unit cube of six tetrahedra adapted by MMG3D_mmg3dlib to the constant size 0.1 (the library
// crates/mmg-sys binds), silent (verbosity -1). Prints the number of adapted tetrahedra and
// nothing else; fails unless Mmg succeeds and the number lies in [TETS_MIN, TETS_MAX] (11012 with
// Mmg 5.8.0).
#include <stdio.h>

#include "mmg/mmg3d/libmmg3d.h"

#define TETS_MIN 7500
#define TETS_MAX 15000

int main(void)
{
  double   vertices[]   = {0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1};
  MMG5_int tetrahedra[] = {1, 2, 4, 8, 1, 6, 2, 8, 1, 4, 3, 8, 1, 3, 7, 8, 1, 5, 6, 8, 1, 7, 5, 8};
  MMG5_pMesh mesh       = NULL;
  MMG5_pSol  met        = NULL;
  MMG5_int   np, ne;

  if (MMG3D_Init_mesh(MMG5_ARG_start, MMG5_ARG_ppMesh, &mesh, MMG5_ARG_ppMet, &met,
                      MMG5_ARG_end) != 1 ||
      MMG3D_Set_iparameter(mesh, met, MMG3D_IPARAM_verbose, -1) != 1 ||
      MMG3D_Set_meshSize(mesh, 8, 6, 0, 0, 0, 0) != 1 ||
      MMG3D_Set_vertices(mesh, vertices, NULL) != 1 ||
      MMG3D_Set_tetrahedra(mesh, tetrahedra, NULL) != 1 ||
      MMG3D_Set_dparameter(mesh, met, MMG3D_DPARAM_hsiz, 0.1) != 1) {
    fprintf(stderr, "error: cannot set up Mmg's mesh\n");
    return 1;
  }
  if (MMG3D_mmg3dlib(mesh, met) != MMG5_SUCCESS) {
    fprintf(stderr, "error: MMG3D_mmg3dlib failed\n");
    return 1;
  }
  if (MMG3D_Get_meshSize(mesh, &np, &ne, NULL, NULL, NULL, NULL) != 1) {
    fprintf(stderr, "error: cannot read Mmg's mesh\n");
    return 1;
  }
  printf("adapted tetrahedra %ld\n", (long)ne);
  MMG3D_Free_all(MMG5_ARG_start, MMG5_ARG_ppMesh, &mesh, MMG5_ARG_ppMet, &met, MMG5_ARG_end);
  if (ne < TETS_MIN || ne > TETS_MAX) {
    fprintf(stderr, "error: %ld tetrahedra, not in [%d, %d]\n", (long)ne, TETS_MIN, TETS_MAX);
    return 1;
  }
  return 0;
}
