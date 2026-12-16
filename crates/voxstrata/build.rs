//! An rpath to the PETSc and libCEED libraries the binary links (`$PETSC_DIR/lib` and
//! `$CEED_DIR/lib`, the installations `petsc-sys` and `ceed-sys` build against): `voxstrata` and
//! the examples (`cells_probe`) run without `LD_LIBRARY_PATH`. The link arguments of a build
//! script apply to its own package, so this is the one place for them (see
//! `crates/petsc-sys/build.rs`).

use std::env;
use std::path::PathBuf;

/// The installation directory in the environment variable `var`.
fn installation(var: &str) -> PathBuf {
    println!("cargo:rerun-if-env-changed={var}");
    env::var(var)
        .map(PathBuf::from)
        .unwrap_or_else(|_| panic!("{var} unset: source deps/install/<config>/env.sh"))
}

fn main() {
    let libs = [
        installation("PETSC_DIR").join("lib"),
        installation("CEED_DIR").join("lib"),
    ];
    // One installation directory usually holds both.
    let mut seen: Vec<&PathBuf> = Vec::new();
    for lib in &libs {
        if !seen.contains(&lib) {
            println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{}", lib.display());
            println!("cargo:rustc-link-arg-examples=-Wl,-rpath,{}", lib.display());
            seen.push(lib);
        }
    }
}
