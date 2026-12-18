//! The unit table. Every quantity of a source is converted to the reference units: um, s, mM,
//! Pa, um^3/s, um^3, Pa*s, um^2/s and um^2. The table is closed: a unit it does not hold is
//! refused with its name, never guessed.

use crate::GeometryError;

/// One millimetre of mercury in pascals. The tree files state node pressures in mmHg.
pub const PA_PER_MMHG: f64 = 133.322_387_415;

/// One litre per minute in cubic micrometres per second. `T.arrow` states terminal flows in
/// litres per minute.
pub const UM3_PER_S_PER_L_PER_MIN: f64 = 1e15 / 60.0;

/// The physical dimension of a unit, which fixes its reference unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dimension {
    Length,
    Time,
    Pressure,
    Volume,
    Flow,
    Concentration,
    Viscosity,
    Diffusivity,
    Permeability,
    Conductance,
    Dimensionless,
}

impl Dimension {
    /// The name of the reference unit of this dimension.
    fn reference_name(self) -> &'static str {
        match self {
            Dimension::Length => "um",
            Dimension::Time => "s",
            Dimension::Pressure => "Pa",
            Dimension::Volume => "um^3",
            Dimension::Flow => "um^3/s",
            Dimension::Concentration => "mM",
            Dimension::Viscosity => "Pa*s",
            Dimension::Diffusivity => "um^2/s",
            Dimension::Permeability => "um^2",
            Dimension::Conductance => "um^3/(s*Pa)",
            Dimension::Dimensionless => "1",
        }
    }
}

/// A unit of the table: its dimension and the factor to the reference unit of that dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    factor: f64,
    dimension: Dimension,
}

/// The units the table holds, as the string of a source, its dimension and its factor.
const TABLE: &[(&str, Dimension, f64)] = &[
    ("m", Dimension::Length, 1e6),
    ("mm", Dimension::Length, 1e3),
    ("um", Dimension::Length, 1.0),
    ("nm", Dimension::Length, 1e-3),
    ("s", Dimension::Time, 1.0),
    ("min", Dimension::Time, 60.0),
    ("h", Dimension::Time, 3600.0),
    ("d", Dimension::Time, 86_400.0),
    ("Pa", Dimension::Pressure, 1.0),
    ("kPa", Dimension::Pressure, 1e3),
    ("mmHg", Dimension::Pressure, PA_PER_MMHG),
    ("m^3", Dimension::Volume, 1e18),
    ("L", Dimension::Volume, 1e15),
    ("mL", Dimension::Volume, 1e12),
    ("mm^3", Dimension::Volume, 1e9),
    ("um^3", Dimension::Volume, 1.0),
    ("L/min", Dimension::Flow, UM3_PER_S_PER_L_PER_MIN),
    ("mL/min", Dimension::Flow, 1e12 / 60.0),
    ("m^3/s", Dimension::Flow, 1e18),
    ("um^3/s", Dimension::Flow, 1.0),
    ("M", Dimension::Concentration, 1e3),
    ("mM", Dimension::Concentration, 1.0),
    ("uM", Dimension::Concentration, 1e-3),
    ("Pa*s", Dimension::Viscosity, 1.0),
    ("mPa*s", Dimension::Viscosity, 1e-3),
    ("m^2/s", Dimension::Diffusivity, 1e12),
    ("um^2/s", Dimension::Diffusivity, 1.0),
    ("m^2", Dimension::Permeability, 1e12),
    ("um^2", Dimension::Permeability, 1.0),
    (
        "L/(mmHg*min)",
        Dimension::Conductance,
        UM3_PER_S_PER_L_PER_MIN / PA_PER_MMHG,
    ),
    ("um^3/(s*Pa)", Dimension::Conductance, 1.0),
    ("1", Dimension::Dimensionless, 1.0),
];

/// The unit suffixes of column names, as the suffix of a column and the unit it states. Matched
/// longest first, so `_L_per_min` wins over any shorter suffix it ends in.
const COLUMN_SUFFIXES: &[(&str, &str)] = &[
    ("_L_per_mmHg_min", "L/(mmHg*min)"),
    ("_L_per_min", "L/min"),
    ("_mmHg", "mmHg"),
    ("_mm", "mm"),
    ("_L", "L"),
];

impl Unit {
    /// The unit of a source's unit string, or an error naming the string if the table does not
    /// hold it.
    pub fn parse(s: &str) -> Result<Unit, GeometryError> {
        TABLE
            .iter()
            .find(|(name, _, _)| *name == s)
            .map(|&(_, dimension, factor)| Unit { factor, dimension })
            .ok_or_else(|| GeometryError::UnknownUnit(s.to_string()))
    }

    /// The length unit of an image whose pixels are `um_per_px` micrometres wide.
    pub fn pixel(um_per_px: f64) -> Unit {
        Unit {
            factor: um_per_px,
            dimension: Dimension::Length,
        }
    }

    /// A value of this unit in the reference unit of its dimension.
    pub fn to_reference(self, x: f64) -> f64 {
        x * self.factor
    }

    /// The reference unit of this unit's dimension, such as `"Pa"` for a pressure.
    pub fn reference_name(self) -> &'static str {
        self.dimension.reference_name()
    }
}

/// The base name and the unit of a column named with a unit suffix, such as
/// `nodes_pressures_mmHg`. A column without a known suffix has no unit stated by its name.
pub fn unit_from_column(name: &str) -> Option<(&str, Unit)> {
    let (suffix, unit) = COLUMN_SUFFIXES
        .iter()
        .filter(|(suffix, _)| name.ends_with(suffix))
        .max_by_key(|(suffix, _)| suffix.len())?;
    let unit = Unit::parse(unit).expect("the suffix table names units of the table");
    Some((&name[..name.len() - suffix.len()], unit))
}
