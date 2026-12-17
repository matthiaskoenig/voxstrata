use geometry::units::{Unit, unit_from_column};

#[test]
fn mmhg_to_pa() {
    assert_eq!(
        Unit::parse("mmHg").unwrap().to_reference(1.0),
        133.322_387_415
    );
}

#[test]
fn litre_to_um3() {
    assert_eq!(Unit::parse("L").unwrap().to_reference(1.0), 1e15);
}

#[test]
fn litre_per_min_to_um3_per_s() {
    assert_eq!(Unit::parse("L/min").unwrap().to_reference(1.0), 1e15 / 60.0);
}

#[test]
fn conductance() {
    let u = Unit::parse("L/(mmHg*min)").unwrap();
    assert!((u.to_reference(1.0) - 1e15 / 60.0 / 133.322_387_415).abs() < 1e-3);
    assert_eq!(u.reference_name(), "um^3/(s*Pa)");
}

#[test]
fn mm_to_um() {
    assert_eq!(Unit::parse("mm").unwrap().to_reference(2.5), 2500.0);
}

#[test]
fn pixel() {
    assert_eq!(Unit::pixel(0.25).to_reference(8.0), 2.0);
    assert_eq!(Unit::pixel(0.25).reference_name(), "um");
}

#[test]
fn reference_names() {
    for (unit, name) in [
        ("nm", "um"),
        ("h", "s"),
        ("kPa", "Pa"),
        ("mL", "um^3"),
        ("mL/min", "um^3/s"),
        ("uM", "mM"),
        ("mPa*s", "Pa*s"),
        ("m^2/s", "um^2/s"),
        ("m^2", "um^2"),
        ("1", "1"),
    ] {
        assert_eq!(Unit::parse(unit).unwrap().reference_name(), name, "{unit}");
    }
}

#[test]
fn unknown_refused() {
    let e = Unit::parse("furlong").unwrap_err().to_string();
    assert!(e.contains("furlong"), "{e}");
}

#[test]
fn column_suffixes() {
    assert_eq!(
        unit_from_column("radius_scaled_mm").unwrap().0,
        "radius_scaled"
    );
    assert_eq!(
        unit_from_column("nodes_pressures_mmHg").unwrap().0,
        "nodes_pressures"
    );
    assert_eq!(unit_from_column("flows_L_per_min").unwrap().0, "flows");
    assert_eq!(
        unit_from_column("conductances_L_per_mmHg_min").unwrap().0,
        "conductances"
    );
    assert_eq!(unit_from_column("volumes_L").unwrap().0, "volumes");
    assert!(unit_from_column("ODE_groups").is_none());
}

#[test]
fn column_units_convert() {
    let (_, u) = unit_from_column("flows_L_per_min").unwrap();
    assert_eq!(u.to_reference(1.0), 1e15 / 60.0);
    let (_, u) = unit_from_column("conductances_L_per_mmHg_min").unwrap();
    assert_eq!(u.reference_name(), "um^3/(s*Pa)");
}
