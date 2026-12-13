//! The scores of triangles and edges against the quality bounds.

use crate::tagged::twice_area;

pub(super) fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

pub(super) fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Whether a split or a length collapse is applied: if the worst score `after` of the elements
/// it creates is no worse than the worst score `before` of those it replaces, or within the
/// bounds.
pub(super) fn accepted(before: f64, after: f64) -> bool {
    after >= before || after >= 1.0
}

/// The score of a triangle by its smallest angle and its SICN against the bounds; `None` unless
/// it is counterclockwise.
pub(super) fn triangle_score(p: [[f64; 2]; 3]) -> Option<f64> {
    let area = twice_area(p[0], p[1], p[2]);
    if area.is_nan() || area <= 0.0 {
        return None;
    }
    // The angle at a corner is `atan2(area, dot)`, which falls as the dot product of its two
    // sides grows: the smallest angle is that of the largest dot product.
    let mut largest = f64::NEG_INFINITY;
    let mut squares = 0.0;
    for i in 0..3 {
        let (a, b, c) = (p[i], p[(i + 1) % 3], p[(i + 2) % 3]);
        let (u, v) = (sub(b, a), sub(c, a));
        largest = largest.max(dot(u, v));
        squares += dot(u, u);
    }
    // libm's atan2, not the platform's (see the workspace's libm dependency).
    let min_angle = libm::atan2(area, largest).to_degrees();
    let sicn = 2.0 * 3f64.sqrt() * area / squares;
    Some((min_angle / 20.0).min(sicn / 0.4))
}

/// The SICN of a triangle (negative if clockwise), as [`Quality`](crate::Quality) measures it.
pub(super) fn triangle_sicn(p: [[f64; 2]; 3]) -> f64 {
    let squares: f64 = (0..3)
        .map(|i| {
            let u = sub(p[(i + 1) % 3], p[i]);
            dot(u, u)
        })
        .sum();
    2.0 * 3f64.sqrt() * twice_area(p[0], p[1], p[2]) / squares
}

/// The score of an edge whose length over the size is `ratio`.
pub(super) fn ratio_score(ratio: f64) -> f64 {
    (ratio / 0.4).min(2.0 / ratio)
}
