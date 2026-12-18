use geometry::Transform;

fn close(a: [f64; 3], b: [f64; 3]) {
    for (x, y) in a.iter().zip(b) {
        assert!((x - y).abs() < 1e-12, "{a:?} != {b:?}");
    }
}

#[test]
fn identity_is_bit_exact() {
    let p = [0.1, 0.2, 0.3];
    assert_eq!(Transform::identity().apply(p), p);
}

#[test]
fn rotation_order_x_then_y_then_z() {
    let t = Transform::trs(1.0, [90.0, 90.0, 0.0], [0.0; 3]);
    // x: (0,1,0) -> (0,0,1); y: (0,0,1) -> (1,0,0)
    close(t.apply([0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]);
}

#[test]
fn rotation_is_counter_clockwise_about_z() {
    close(
        Transform::trs(1.0, [0.0, 0.0, 90.0], [0.0; 3]).apply([1.0, 0.0, 0.0]),
        [0.0, 1.0, 0.0],
    );
}

#[test]
fn translate_after_scale() {
    assert_eq!(
        Transform::trs(2.0, [0.0; 3], [1.0, 0.0, 0.0]).apply([1.0, 1.0, 1.0]),
        [3.0, 2.0, 2.0]
    );
}

#[test]
fn similarity_has_uniform_scale() {
    let t = Transform::trs(3.0, [10.0, 20.0, 30.0], [5.0; 3]);
    assert!((t.uniform_scale().unwrap() - 3.0).abs() < 1e-12);
}

#[test]
fn shear_has_none() {
    let mut m = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    m[0][1] = 0.5;
    assert!(Transform::matrix(m).uniform_scale().is_none());
}

#[test]
fn non_uniform_scale_has_none() {
    let m = [
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!(Transform::matrix(m).uniform_scale().is_none());
}

#[test]
fn reflection_keeps_the_positive_scale() {
    let m = [
        [-2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!((Transform::matrix(m).uniform_scale().unwrap() - 2.0).abs() < 1e-12);
}

#[test]
fn projective_matrix_has_none() {
    let mut m = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    m[3][0] = 0.1;
    assert!(Transform::matrix(m).uniform_scale().is_none());
}

#[test]
fn trs_2d_ignores_z_in_xy() {
    let t = Transform::trs_2d(2.0, 90.0, [1.0, 0.0]);
    let a = t.apply([1.0, 0.0, 7.0]);
    let b = t.apply([1.0, 0.0, -3.0]);
    close([a[0], a[1], 0.0], [1.0, 2.0, 0.0]);
    assert_eq!(a[..2], b[..2]);
}

#[test]
fn planar_similarity_keeps_its_scale() {
    let t = Transform::trs_2d(3.0, 30.0, [1.0, 2.0]);
    assert!((t.uniform_scale().unwrap() - 3.0).abs() < 1e-12);
    let c = 0.5_f64.sqrt() * 2.0;
    let m = Transform::matrix_2d([[c, -c, 4.0], [c, c, 5.0], [0.0, 0.0, 1.0]]);
    assert!((m.uniform_scale().unwrap() - 2.0).abs() < 1e-12);
}

#[test]
fn planar_shear_has_none() {
    let m = Transform::matrix_2d([[1.0, 0.5, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!(m.uniform_scale().is_none());
}

#[test]
fn matrix_2d_embeds_into_4x4() {
    let t = Transform::matrix_2d([[1.0, 0.0, 5.0], [0.0, 1.0, 6.0], [0.0, 0.0, 1.0]]);
    assert_eq!(t.apply([1.0, 1.0, 9.0]), [6.0, 7.0, 9.0]);
}

#[test]
fn from_spec_of_nothing_is_the_identity_bit_for_bit() {
    use contracts::model::TransformSpec;
    let spec = TransformSpec::Trs {
        scale: 1.0,
        rotate_deg: None,
        translate_um: None,
    };
    let p = [0.1, -2.5e-7, 3.3];
    assert_eq!(
        Transform::from_spec(&spec, 3).unwrap(),
        Transform::identity()
    );
    assert_eq!(
        Transform::from_spec(&spec, 2).unwrap(),
        Transform::identity()
    );
    assert_eq!(
        Transform::from_spec(&spec, 3)
            .unwrap()
            .apply(p)
            .map(f64::to_bits),
        p.map(f64::to_bits)
    );
}

#[test]
fn from_spec_takes_the_forms_of_both_dimensions() {
    use contracts::model::{Rotation, TransformSpec};
    let trs = |rotate_deg, translate_um| TransformSpec::Trs {
        scale: 2.0,
        rotate_deg,
        translate_um,
    };
    assert_eq!(
        Transform::from_spec(
            &trs(
                Some(Rotation::Axes(vec![10.0, 20.0, 30.0])),
                Some(vec![1.0, 2.0, 3.0])
            ),
            3
        )
        .unwrap(),
        Transform::trs(2.0, [10.0, 20.0, 30.0], [1.0, 2.0, 3.0])
    );
    assert_eq!(
        Transform::from_spec(&trs(Some(Rotation::Angle(30.0)), Some(vec![1.0, 2.0])), 2).unwrap(),
        Transform::trs_2d(2.0, 30.0, [1.0, 2.0])
    );
    assert_eq!(
        Transform::from_spec(&trs(None, Some(vec![1.0, 2.0])), 2).unwrap(),
        Transform::trs_2d(2.0, 0.0, [1.0, 2.0])
    );
    let m3 = [[0.0, -1.0, 5.0], [1.0, 0.0, 6.0], [0.0, 0.0, 1.0]];
    assert_eq!(
        Transform::from_spec(
            &TransformSpec::Matrix {
                matrix: m3.iter().map(|r| r.to_vec()).collect()
            },
            2
        )
        .unwrap(),
        Transform::matrix_2d(m3)
    );
    let m4 = [
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, 6.0],
        [0.0, 0.0, 1.0, 7.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let t = Transform::from_spec(
        &TransformSpec::Matrix {
            matrix: m4.iter().map(|r| r.to_vec()).collect(),
        },
        3,
    )
    .unwrap();
    assert_eq!(t, Transform::matrix(m4));
    assert_eq!(t.to_matrix(), m4);
}

#[test]
fn from_spec_refuses_a_shape_of_another_dimension() {
    use contracts::model::{Rotation, TransformSpec};
    let trs = |rotate_deg, translate_um| TransformSpec::Trs {
        scale: 1.0,
        rotate_deg,
        translate_um,
    };
    for (spec, dimension, words) in [
        (
            trs(Some(Rotation::Angle(30.0)), None),
            3,
            "1 rotation angles",
        ),
        (
            trs(Some(Rotation::Axes(vec![1.0, 2.0])), None),
            3,
            "2 rotation angles",
        ),
        (trs(None, Some(vec![1.0, 2.0])), 3, "2 translation values"),
        (
            trs(Some(Rotation::Axes(vec![1.0; 3])), None),
            2,
            "3 rotation angles",
        ),
        (
            TransformSpec::Matrix {
                matrix: vec![vec![1.0, 0.0, 0.0]; 3],
            },
            3,
            "4 x 4",
        ),
        (
            TransformSpec::Matrix {
                matrix: vec![vec![1.0; 4], vec![1.0; 3], vec![1.0; 4], vec![1.0; 4]],
            },
            3,
            "4 x 4",
        ),
    ] {
        let e = Transform::from_spec(&spec, dimension)
            .unwrap_err()
            .to_string();
        assert!(e.contains(words), "{e}");
        assert!(e.contains(&format!("{dimension}D")), "{e}");
    }
}
