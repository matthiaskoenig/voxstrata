//! Matrix-free seven-point stencils, with negative off-diagonal entries.
//! Off-domain neighbors point back to the row and have zero weight.

#[derive(Clone, Copy, Default)]
pub(super) struct Row {
    pub diagonal: f64,
    pub weights: [f64; 6],
    pub neighbors: [usize; 6],
}

impl Row {
    #[inline]
    fn neighbors_sum(&self, x: &[f64]) -> f64 {
        (0..6).map(|d| self.weights[d] * x[self.neighbors[d]]).sum()
    }
    #[inline]
    fn value(&self, x: &[f64], i: usize) -> f64 {
        self.diagonal * x[i] - self.neighbors_sum(x)
    }
}

fn dot(x: &[f64], y: &[f64]) -> f64 {
    x.iter().zip(y).map(|(x, y)| x * y).sum()
}

fn apply(a: &[Row], x: &[f64], y: &mut [f64]) {
    for (i, row) in a.iter().enumerate() {
        y[i] = row.value(x, i);
    }
}

/// Solve the pressure *correction*. The base state is the exact linear profile.
/// Two fixed pressure faces make the discrete Laplacian positive definite.
pub(super) fn cg(a: &[Row], rhs: &[f64]) -> Result<Vec<f64>, &'static str> {
    let n = rhs.len();
    let mut x = vec![0.0; n];
    let mut r = rhs.to_vec();
    let mut p = r.clone();
    let mut ap = vec![0.0; n];
    let mut rr = dot(&r, &r);
    let tol = 1e-24 * rr;
    for _ in 0..=n.min(1024) {
        if rr <= tol {
            return Ok(x);
        }
        apply(a, &p, &mut ap);
        let alpha = rr / dot(&p, &ap);
        for i in 0..n {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        let next = dot(&r, &r);
        let beta = next / rr;
        for i in 0..n {
            p[i] = r[i] + beta * p[i];
        }
        rr = next;
    }
    Err("Darcy pressure correction did not converge")
}

/// One symmetric Gauss-Seidel sweep from zero as a right preconditioner.
fn precondition(a: &[Row], b: &[f64], z: &mut [f64]) {
    z.fill(0.);
    for (i, row) in a.iter().enumerate() {
        z[i] = (b[i] + row.neighbors_sum(z)) / row.diagonal;
    }
    for (i, row) in a.iter().enumerate().rev() {
        z[i] = (b[i] + row.neighbors_sum(z)) / row.diagonal;
    }
}

/// Backward Euler with upwind advection gives a nonsymmetric M-matrix.
/// BiCGSTAB solves it from the previous concentration. Restart from the
/// true residual after loss of biorthogonality. Never return an unchecked iterate.
pub(super) fn bicgstab(
    a: &[Row],
    b: &[f64],
    x: &mut [f64],
    tolerance: f64,
) -> Result<(), &'static str> {
    let n = b.len();
    let mut r = vec![0.; n];
    let mut p = r.clone();
    let mut v = r.clone();
    let mut z = r.clone();
    let mut t = r.clone();
    let tol = tolerance * tolerance;
    for _ in 0..5 {
        for (i, row) in a.iter().enumerate() {
            r[i] = b[i] - row.value(x, i);
        }
        if dot(&r, &r) <= tol {
            return Ok(());
        }
        let shadow = r.clone();
        let mut rho = dot(&r, &r);
        p.copy_from_slice(&r);
        for _ in 0..256 {
            precondition(a, &p, &mut z);
            apply(a, &z, &mut v);
            let alpha = rho / dot(&shadow, &v);
            if !alpha.is_finite() {
                break;
            }
            for i in 0..n {
                x[i] += alpha * z[i];
                r[i] -= alpha * v[i];
            }
            if dot(&r, &r) <= tol {
                break;
            }
            precondition(a, &r, &mut z);
            apply(a, &z, &mut t);
            let omega = dot(&t, &r) / dot(&t, &t);
            if !omega.is_finite() || omega == 0. {
                break;
            }
            for i in 0..n {
                x[i] += omega * z[i];
                r[i] -= omega * t[i];
            }
            if dot(&r, &r) <= tol {
                break;
            }
            let next = dot(&shadow, &r);
            let beta = (next / rho) * (alpha / omega);
            for i in 0..n {
                p[i] = r[i] + beta * (p[i] - omega * v[i]);
            }
            rho = next;
        }
    }
    Err("implicit solute transport did not converge")
}
