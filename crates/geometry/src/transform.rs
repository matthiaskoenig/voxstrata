//! The transform of a source into the model frame. The importer applies it after converting the
//! units of the source, so every source lands in one reference frame in um.

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Relative tolerance of the similarity test of [`Transform::uniform_scale`].
const SIMILARITY_TOLERANCE: f64 = 1e-12;

/// An affine map of points in um, held as a 4x4 matrix acting on column vectors. The last row is
/// `[0, 0, 0, 1]` for every transform built by this type except through [`Transform::matrix`],
/// whose last row `apply` ignores and `uniform_scale` requires to be `[0, 0, 0, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    m: [[f64; 4]; 4],
}

impl Transform {
    /// The map that leaves every point as it is.
    pub fn identity() -> Self {
        Self { m: IDENTITY }
    }

    /// Scale by `scale`, then rotate, then translate by `translate_um`. The rotations are about
    /// the fixed x, then y, then z axes (extrinsic), the angles in degrees, positive
    /// counter-clockwise looking down the axis toward the origin (right-handed).
    pub fn trs(scale: f64, rotate_deg: [f64; 3], translate_um: [f64; 3]) -> Self {
        let [rx, ry, rz] = rotate_deg.map(f64::to_radians);
        let (sx, cx) = rx.sin_cos();
        let (sy, cy) = ry.sin_cos();
        let (sz, cz) = rz.sin_cos();
        let rot_x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
        let rot_y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
        let rot_z = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
        // R = Rz * Ry * Rx: x acts first on a point.
        let r = mul3(&rot_z, &mul3(&rot_y, &rot_x));
        let mut m = IDENTITY;
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = r[i][j] * scale;
            }
            m[i][3] = translate_um[i];
        }
        Self { m }
    }

    /// A transform of the xy plane: scale the x and y coordinates by `scale`, rotate them by
    /// `rotate_deg` degrees counter-clockwise about z, then translate. The z coordinate is
    /// scaled by `scale` too, so a planar similarity is a similarity of the 4x4 with uniform
    /// scale `scale`. The z of a 2D model is never used.
    pub fn trs_2d(scale: f64, rotate_deg: f64, translate_um: [f64; 2]) -> Self {
        let (s, c) = rotate_deg.to_radians().sin_cos();
        let mut m = IDENTITY;
        m[0] = [c * scale, -s * scale, 0.0, translate_um[0]];
        m[1] = [s * scale, c * scale, 0.0, translate_um[1]];
        m[2][2] = scale;
        Self { m }
    }

    /// A transform given as its 4x4 affine matrix, acting on column vectors.
    pub fn matrix(m: [[f64; 4]; 4]) -> Self {
        Self { m }
    }

    /// A transform of the xy plane given as a 3x3 homogeneous matrix. The z coordinate is
    /// scaled by the square root of |det| of the 2x2 linear part, so a planar similarity is a
    /// similarity of the 4x4 with the same scale, and a 2x2 that is not one still has none.
    pub fn matrix_2d(m: [[f64; 3]; 3]) -> Self {
        let mut out = IDENTITY;
        out[2][2] = (m[0][0] * m[1][1] - m[0][1] * m[1][0]).abs().sqrt();
        for i in 0..2 {
            out[i][0] = m[i][0];
            out[i][1] = m[i][1];
            out[i][3] = m[i][2];
        }
        out[3][0] = m[2][0];
        out[3][1] = m[2][1];
        Self { m: out }
    }

    /// The image of the point `p`. The identity returns `p` bit for bit, so a source without a
    /// transform keeps the exact values of its unit conversion.
    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        if self.m == IDENTITY {
            return p;
        }
        let row = |i: usize| {
            self.m[i][0] * p[0] + self.m[i][1] * p[1] + self.m[i][2] * p[2] + self.m[i][3]
        };
        [row(0), row(1), row(2)]
    }

    /// The factor `s` by which the transform scales every length, `Some` only for a similarity:
    /// the linear part is a rotation times a uniform scale `s > 0`, plus a translation, to a
    /// relative tolerance of 1e-12. A reflection counts as a similarity, with `s` the positive
    /// scale. A shear, a non-uniform scale, a degenerate matrix or a last row other than
    /// `[0, 0, 0, 1]` give `None`.
    pub fn uniform_scale(&self) -> Option<f64> {
        if self.m[3] != [0.0, 0.0, 0.0, 1.0] {
            return None;
        }
        // The linear part A satisfies A^T A = s^2 I.
        let mut gram = [[0.0; 3]; 3];
        for (i, row) in gram.iter_mut().enumerate() {
            for (j, g) in row.iter_mut().enumerate() {
                *g = (0..3).map(|k| self.m[k][i] * self.m[k][j]).sum();
            }
        }
        let s2 = (gram[0][0] + gram[1][1] + gram[2][2]) / 3.0;
        if !s2.is_finite() || s2 <= 0.0 {
            return None;
        }
        for (i, row) in gram.iter().enumerate() {
            for (j, g) in row.iter().enumerate() {
                let expected = if i == j { s2 } else { 0.0 };
                if (g - expected).abs() > SIMILARITY_TOLERANCE * s2 {
                    return None;
                }
            }
        }
        Some(s2.sqrt())
    }
}

fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}
