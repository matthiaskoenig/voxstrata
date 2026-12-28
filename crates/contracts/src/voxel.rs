//! The voxel grid: the scene variant `format: "voxels"` ([`VoxelSpec`]), the options of the voxel
//! engine in a study (`voxel`, [`VoxelOptions`]), and the checks of a study against its scene
//! for the two engines ([`check_voxels`] for the voxel engine, [`check_fem`] for the finite
//! elements).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Bile, CellsSpec, Coefficient, Condition, ContractError, FieldSpec, MeshSource, Perfusion,
    Phase, Scene, SpeciesLink, Study, TimeSpec, VESSEL_ARRAYS,
};

fn invalid(message: String) -> ContractError {
    ContractError::Invalid(message)
}

/// The exact Darcy solution for a homogeneous box with two opposite faces at
/// fixed pressure. The other four faces are sealed. Ordered low to high coordinate.
#[derive(Clone, Copy, Debug)]
pub struct DarcyChannel {
    pub axis: usize,
    pub tags: [&'static str; 2],
    pub pressure_pa: [f64; 2],
    /// Signed volume flow in um^3/s through one voxel face, positive towards +axis.
    pub face_flow: f64,
    /// Which faces also hold concentrations, shared by all fields on the plan.
    pub reservoirs: [bool; 2],
}

impl DarcyChannel {
    /// A one-voxel-wide perfused sinusoid supplies an implicit cell map named
    /// `zonation`. Its endpoints are the inlet and outlet faces. Only build
    /// the map when requested, preserving existing uniform channel studies.
    pub fn uses_zonation(&self, study: &Study, dims: [usize; 3]) -> bool {
        self.face_flow != 0.0
            && dims
                .iter()
                .enumerate()
                .all(|(i, &n)| i == self.axis || n == 1)
            && !study.voxel.as_ref().is_some_and(|v| v.exclusive.is_some())
            && study
                .cells
                .iter()
                .flat_map(|c| &c.parameters)
                .any(|p| p.value.maps().is_some() || p.replace.is_some())
    }

    /// Resolve and validate pressure and solute boundaries on an avascular grid.
    pub fn from_study(
        study: &Study,
        dims: [usize; 3],
        h: f64,
    ) -> Result<Option<Self>, ContractError> {
        let Some(p) = &study.perfusion else {
            if study.fields.iter().any(|f| f.advection) {
                return Err(invalid("avascular advection needs perfusion".into()));
            }
            return Ok(None);
        };
        let Coefficient::Constant(k) = p.k_across else {
            return Err(invalid(
                "avascular perfusion needs constant k_across".into(),
            ));
        };
        if p.direction.is_some()
            || p.k_along.is_some()
            || !p.terminal_conductance_total_um3_per_s_pa.is_empty()
        {
            return Err(invalid(
                "avascular perfusion takes no direction, k_along or terminals".into(),
            ));
        }
        let pressures = |tag: &str| {
            p.boundaries
                .iter()
                .find(|b| b.tag == tag)
                .map(|b| b.pressure)
        };
        let pairs = [["x_min", "x_max"], ["y_min", "y_max"], ["z_min", "z_max"]];
        let (axis, tags, pressure_pa) = pairs
            .into_iter()
            .enumerate()
            .find_map(|(axis, tags)| {
                let [lo, hi] = tags.map(pressures);
                (p.boundaries.len() == 2).then_some((axis, tags, [lo?, hi?]))
            })
            .ok_or_else(|| {
                invalid(
                    "avascular perfusion requires opposite pressure faces \
                x_min and x_max, y_min and y_max or z_min and z_max"
                        .into(),
                )
            })?;
        let drop = pressure_pa[0] - pressure_pa[1];
        let velocity = (k / p.viscosity) * (drop / (dims[axis] as f64 * h));
        let face_flow = velocity * h.powi(2);
        let area_faces = dims
            .iter()
            .enumerate()
            .filter(|(d, _)| *d != axis)
            .map(|(_, n)| *n as f64)
            .product::<f64>();
        if !(k > 0.0
            && p.viscosity > 0.0
            && (face_flow * area_faces).is_finite()
            && (velocity as f32).is_finite()
            && pressure_pa.iter().all(|&x| (x as f32).is_finite()))
            || (drop != 0.0 && face_flow == 0.0)
        {
            return Err(invalid(
                "invalid or unrepresentable avascular pressure or Darcy flow".into(),
            ));
        }
        let mut common = None;
        for f in &study.fields {
            if !f.advection {
                return Err(invalid(format!(
                    "field '{}': avascular perfusion requires advection=true",
                    f.id
                )));
            }
            let reservoirs = tags.map(|tag| f.boundaries.iter().any(|b| b.tag == tag));
            let valid = f.boundaries.iter().all(|b| {
                matches!(b.condition,Condition::Dirichlet{value} if value.is_finite() && value>=0.0)
            });
            let has_inlet = if drop == 0.0 {
                reservoirs.contains(&true)
            } else {
                reservoirs[usize::from(drop < 0.0)]
            };
            if !valid
                || !has_inlet
                || reservoirs.iter().filter(|&&b| b).count() != f.boundaries.len()
            {
                return Err(invalid(format!(
                    "field '{}': give a nonnegative dirichlet concentration on the upstream \
                     pressure face and optionally on the downstream face",
                    f.id
                )));
            }
            if common
                .replace(reservoirs)
                .is_some_and(|old| old != reservoirs)
            {
                return Err(invalid(
                    "avascular fields must use the same reservoir faces".into(),
                ));
            }
        }
        Ok(Some(Self {
            axis,
            tags,
            pressure_pa,
            face_flow,
            reservoirs: common.unwrap_or_default(),
        }))
    }
}

/// A spatial initial profile of a dimensionless parameter governed by an SBML rate rule.
/// Values replace the model start once, after its initial assignments, before the first output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(extend(
    "unevaluatedProperties" = false,
    "not" = {"anyOf": [
        {"required": ["radius_um", "semiaxes_um"]},
        {"required": ["radius_um", "rotation_deg"]}
    ]}
))]
pub struct InitialState {
    /// SBML parameter id.
    pub id: String,
    /// Centre in physical x, y, z coordinates in um.
    pub center_um: [f64; 3],
    #[serde(flatten)]
    pub shape: InitialShape,
    /// Value where the voxel centre lies inside or on the surface.
    pub inside: f64,
    /// Value in the rest of the tissue.
    pub outside: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum InitialShape {
    Sphere {
        #[schemars(extend("exclusiveMinimum" = 0))]
        radius_um: f64,
    },
    Ellipsoid {
        /// Positive semi-axis lengths in local x, y, z order in um.
        #[schemars(extend("items" = {"type":"number", "exclusiveMinimum":0}))]
        semiaxes_um: [f64; 3],
        /// Right-handed rotations about fixed x, then y, then z, in degrees.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation_deg: Option<[f64; 3]>,
    },
}

/// Precomputed physical region for repeated voxel-centre tests.
pub struct InitialRegion {
    center: [f64; 3],
    axes: [f64; 3],
    local: Option<[[f64; 3]; 3]>,
}

impl InitialState {
    /// Prepare a validated start once per grid.
    pub fn region(&self) -> InitialRegion {
        let center = self.center_um;
        let (axes, angles) = match self.shape {
            InitialShape::Sphere { radius_um } => ([radius_um; 3], None),
            InitialShape::Ellipsoid {
                semiaxes_um,
                rotation_deg,
            } => (semiaxes_um, rotation_deg),
        };
        // Rows of the inverse rotation (Rz Ry Rx)^T.
        let local = angles.map(|angles| {
            let [(sx, cx), (sy, cy), (sz, cz)] =
                angles.map(|deg| (deg % 360.0).to_radians().sin_cos());
            [
                [cz * cy, sz * cy, -sy],
                [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx],
                [cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx],
            ]
        });
        InitialRegion {
            center,
            axes,
            local,
        }
    }
}

impl InitialRegion {
    pub fn contains(&self, xyz: [f64; 3]) -> bool {
        self.normalized_radius(xyz) <= 1.0
    }

    /// Distance from the center in ellipsoid coordinates; the boundary is one.
    pub fn normalized_radius(&self, xyz: [f64; 3]) -> f64 {
        let [x, y, z] = std::array::from_fn(|i| xyz[i] - self.center[i]);
        let [a, b, c] = self.axes;
        if a == b && b == c {
            return x.hypot(y).hypot(z) / a;
        }
        let [u, v, w] = self.local.map_or([x, y, z], |rows| {
            rows.map(|[i, j, k]| i * x + j * y + k * z)
        });
        (u / a).hypot(v / b).hypot(w / c)
    }
}

/// A read-only local signal. An occupancy is a physical fraction of a fixed
/// reference volume. It never declares a new material or storage volume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Neighborhood {
    /// Dimensionless SBML occupancy state in [0, 1], governed by a rate rule.
    pub occupancy: String,
    /// Independent dimensionless SBML input receiving the mean over supported neighbours.
    pub target: String,
    /// Optional input receiving the share of the full stencil that has support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_target: Option<String>,
    pub operator: NeighborhoodOperator,
    /// Centre-to-centre distance limit for radius_mean only, in um.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub radius_um: Option<f64>,
    /// Contacts excluded in both directions for face_contact only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_faces: Vec<BlockedFace>,
}

impl Neighborhood {
    /// In point-parameter order, mean then optional support.
    pub fn targets(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.target).chain(&self.support_target)
    }
}

/// Neighbourhoods exclude the focal voxel and all positions outside the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NeighborhoodOperator {
    /// Mean weighted by open area of the six touching faces.
    FaceContact,
    /// Mean weighted by physical volume of voxel centres within radius_um.
    RadiusMean,
}

/// A face shared by two voxels of an avascular grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlockedFace {
    /// Zero-based x, y, z indices of the voxel on the lower side.
    pub voxel: [usize; 3],
    /// Positive axis from that voxel to the other.
    pub axis: FaceAxis,
}

/// The normal of a positive grid face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FaceAxis {
    X,
    Y,
    Z,
}

/// How the terminals of the vessel trees meet the tissue of a voxel grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VoxelTerminals {
    /// As the finite elements' beads: every voxel whose centre lies in a terminal's bead is held
    /// at the pressure of its tree's tag (`A_terminal`, `P_terminal`, `V_terminal`) and, for the
    /// inflow trees, at the inflow concentration. The trees themselves are not simulated.
    Beads,
    /// The trees are simulated: their roots carry the tags `A_root`, `P_root` and `V_root`, and
    /// each terminal exchanges with the blood of the voxels in a ball around it.
    Trees,
}

impl VoxelTerminals {
    /// The tags of the mode, inflow trees first: the arterial, the portal and the venous one.
    pub fn tags(self) -> [&'static str; 3] {
        match self {
            VoxelTerminals::Beads => ["A_terminal", "P_terminal", "V_terminal"],
            VoxelTerminals::Trees => ["A_root", "P_root", "V_root"],
        }
    }

    /// The tags blood enters by, those of the arterial and the portal tree.
    pub fn inflow_tags(self) -> [&'static str; 2] {
        let [a, p, _] = self.tags();
        [a, p]
    }

    /// The tags whose pressure a study has to give: all three with beads, which have no other
    /// source of a pressure, and `V_root` alone with trees, whose inflow roots default to the
    /// pressures of the root nodes of the vessel set.
    pub fn required_pressures(self) -> &'static [&'static str] {
        match self {
            VoxelTerminals::Beads => &["A_terminal", "P_terminal", "V_terminal"],
            VoxelTerminals::Trees => &["V_root"],
        }
    }

    /// The default of [`VoxelSpec::carve_lumen`]: the trees carry the blood of their lumen
    /// themselves, beads do not simulate it.
    fn carves_by_default(self) -> bool {
        matches!(self, VoxelTerminals::Trees)
    }

    /// The name of the mode in a scene file.
    fn name(self) -> &'static str {
        match self {
            VoxelTerminals::Beads => "beads",
            VoxelTerminals::Trees => "trees",
        }
    }
}

/// A liver vessel set on a regular grid of cubic voxels, which the voxel engine runs (not the
/// finite elements). 3D only.
///
/// The grid covers the box `bounds_um` with voxels of edge `voxel_um`; each extent of the box is
/// a whole number of voxels ([`grid_dims`]). Its JSON is checked by [`Scene::load`], and
/// `carve_lumen` takes its default from `terminals` there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(from = "VoxelSpecRepr", into = "VoxelSpecRepr")]
#[schemars(with = "VoxelSpecRepr")]
pub struct VoxelSpec {
    /// The directory holding the `graphs/` of the vessel set; `Scene::load` stores the absolute
    /// path.
    pub path: PathBuf,
    /// Lower and upper corner of the grid's box in um.
    pub bounds_um: [[f64; 3]; 2],
    /// The edge of a voxel in um.
    pub voxel_um: f64,
    /// How the terminals meet the tissue.
    pub terminals: VoxelTerminals,
    /// With beads: the radius of a bead in um, at least the terminal's own vessel radius (the
    /// larger of the two is used). Absent, a bead is as wide as its vessel.
    pub bead_um: Option<f64>,
    /// With trees: the radius in um of the ball of voxels a terminal exchanges with.
    pub terminal_ball_um: Option<f64>,
    /// Whether the vessels' lumen is taken out of the tissue of the voxels it fills. True by
    /// default with trees; always false with beads.
    pub carve_lumen: bool,
}

/// The JSON of [`VoxelSpec`]: `carve_lumen` may be left out, and its default depends on
/// `terminals`.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VoxelSpecRepr {
    /// Path of the directory holding `graphs/` (the Arrow files of the vessel set); relative
    /// paths resolve against the directory of the scene file (`Scene::load` stores the absolute
    /// path).
    path: PathBuf,
    /// Lower and upper corner of the grid's box in um; each extent must be a whole number of
    /// voxels.
    bounds_um: [[f64; 3]; 2],
    /// The edge of a voxel in um, must be > 0.
    #[schemars(extend("exclusiveMinimum" = 0))]
    voxel_um: f64,
    /// How the terminals meet the tissue: `beads`, voxels held at the terminal pressure and
    /// inflow concentration as the finite elements' beads, or `trees`, the trees simulated and
    /// each terminal exchanging with a ball of voxels.
    terminals: VoxelTerminals,
    /// Beads only: the radius of a bead in um, the larger of it and the terminal's vessel radius
    /// is used. Absent: the vessel radius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    bead_um: Option<f64>,
    /// Trees only, and required there: the radius in um of the ball of voxels a terminal
    /// exchanges with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    terminal_ball_um: Option<f64>,
    /// Whether the vessels' lumen is taken out of the tissue of the voxels it fills. Absent: true
    /// with trees; with beads it must be false (the beads do not simulate the trees).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carve_lumen: Option<bool>,
}

impl From<VoxelSpecRepr> for VoxelSpec {
    fn from(r: VoxelSpecRepr) -> VoxelSpec {
        VoxelSpec {
            path: r.path,
            bounds_um: r.bounds_um,
            voxel_um: r.voxel_um,
            terminals: r.terminals,
            bead_um: r.bead_um,
            terminal_ball_um: r.terminal_ball_um,
            carve_lumen: r.carve_lumen.unwrap_or(r.terminals.carves_by_default()),
        }
    }
}

impl From<VoxelSpec> for VoxelSpecRepr {
    fn from(s: VoxelSpec) -> VoxelSpecRepr {
        VoxelSpecRepr {
            path: s.path,
            bounds_um: s.bounds_um,
            voxel_um: s.voxel_um,
            terminals: s.terminals,
            bead_um: s.bead_um,
            terminal_ball_um: s.terminal_ball_um,
            // A default is left out again.
            carve_lumen: (s.carve_lumen != s.terminals.carves_by_default())
                .then_some(s.carve_lumen),
        }
    }
}

/// The number of voxels of edge `voxel_um` along x, y and z of the box `bounds_um`.
///
/// Errors, each message naming the axis and the values: a `voxel_um` that is not finite and > 0;
/// a bound that is not finite; a lower corner not below the upper one; an extent that is not a
/// whole number of voxels (to a relative 1e-9, the rounding of the bounds' decimal digits); and a
/// grid whose voxel count does not fit a `usize`. A grid is never rounded to fit.
pub fn grid_dims(bounds_um: [[f64; 3]; 2], voxel_um: f64) -> Result<[usize; 3], ContractError> {
    if !(voxel_um.is_finite() && voxel_um > 0.0) {
        return Err(invalid(format!(
            "voxel_um must be finite and > 0, got {voxel_um}"
        )));
    }
    let [lo, hi] = bounds_um;
    let mut dims = [0; 3];
    for (k, axis) in ["x", "y", "z"].into_iter().enumerate() {
        let (lo, hi) = (lo[k], hi[k]);
        if !(lo.is_finite() && hi.is_finite()) {
            return Err(invalid(format!(
                "bounds_um must be finite: on {axis} they run from {lo} to {hi}"
            )));
        }
        if lo >= hi {
            return Err(invalid(format!(
                "bounds_um is no box: on {axis} the lower corner {lo} is not below the upper \
                 corner {hi}"
            )));
        }
        let extent = hi - lo;
        let voxels = extent / voxel_um;
        let count = voxels.round();
        // `count` is finite or infinite, never NaN: the extent and the voxel size are finite and
        // positive. On 64 bits `usize::MAX as f64` rounds up to 2^64, past every usize.
        if count >= usize::MAX as f64 {
            return Err(invalid(format!(
                "bounds_um on {axis} span {extent} um, {voxels} voxels of voxel_um {voxel_um}, \
                 more than a voxel index can count"
            )));
        }
        if count < 1.0 || (voxels - count).abs() > 1e-9 * count {
            return Err(invalid(format!(
                "bounds_um on {axis} span {extent} um (from {lo} to {hi}), which is not a \
                 multiple of voxel_um {voxel_um} ({voxels} voxels)"
            )));
        }
        dims[k] = count as usize;
    }
    let [nx, ny, nz] = dims;
    if nx.checked_mul(ny).and_then(|n| n.checked_mul(nz)).is_none() {
        return Err(invalid(format!(
            "the grid of {nx} x {ny} x {nz} voxels (voxel_um {voxel_um}) has more voxels than a \
             voxel index can count"
        )));
    }
    Ok(dims)
}

/// The edge of a chunk of a level of the multiscale image of the voxel grid, in voxels.
pub const CHUNK: usize = 64;

/// The voxels along x, y and z of each level of an image of `dims` voxels: level 0 is `dims`,
/// each next one halves every axis rounding up, and the last is the first that fits a chunk
/// ([`CHUNK`] voxels per axis).
pub fn level_dims(dims: [usize; 3]) -> Vec<[usize; 3]> {
    let mut levels = vec![dims];
    let mut d = dims;
    while d.iter().any(|&n| n > CHUNK) {
        d = d.map(|n| n.div_ceil(2));
        levels.push(d);
    }
    levels
}

impl VoxelSpec {
    /// Whether the grid is a whole number of voxels and the terminal sizes suit the mode. What
    /// only the vessel set can tell (a terminal outside the box) is checked when it is read.
    pub fn validate(&self) -> Result<(), ContractError> {
        grid_dims(self.bounds_um, self.voxel_um)?;
        let mode = self.terminals.name();
        let positive = |what: &str, value: Option<f64>| match value {
            Some(v) if !(v.is_finite() && v > 0.0) => Err(invalid(format!(
                "mesh.{what} must be finite and > 0, got {v}"
            ))),
            _ => Ok(()),
        };
        positive("bead_um", self.bead_um)?;
        positive("terminal_ball_um", self.terminal_ball_um)?;
        match self.terminals {
            VoxelTerminals::Beads => {
                if self.carve_lumen {
                    return Err(invalid(format!(
                        "mesh.carve_lumen must be false with mesh.terminals \"{mode}\": beads do \
                         not simulate the trees, so their lumen is no blood of the run and stays \
                         tissue"
                    )));
                }
                if self.terminal_ball_um.is_some() {
                    return Err(invalid(format!(
                        "mesh.terminal_ball_um is the exchange ball of a simulated tree, which \
                         mesh.terminals \"{mode}\" has none of: leave it out, or give bead_um"
                    )));
                }
            }
            VoxelTerminals::Trees => {
                if self.bead_um.is_some() {
                    return Err(invalid(format!(
                        "mesh.bead_um is the bead of mesh.terminals \"beads\", not of \
                         \"{mode}\": leave it out, or give terminal_ball_um"
                    )));
                }
                if self.terminal_ball_um.is_none() {
                    return Err(invalid(format!(
                        "mesh.terminals \"{mode}\" needs mesh.terminal_ball_um, the radius in um \
                         of the ball of voxels a terminal exchanges with"
                    )));
                }
            }
        }
        Ok(())
    }

    /// The number of voxels along x, y and z ([`grid_dims`]).
    pub fn dims(&self) -> Result<[usize; 3], ContractError> {
        grid_dims(self.bounds_um, self.voxel_um)
    }
}

/// The floating point precision of the voxel engine's states and kernels on a GPU
/// (`voxel.precision`). The CPU reference always computes in double whatever is asked, and the
/// GPU's single and double precision are checked against it; sums of amounts and balances are
/// double on both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Precision {
    /// 32-bit states, the default.
    #[default]
    Single,
    /// 64-bit states.
    Double,
}

/// How a field is carried along the vessel trees of a voxels scene with `terminals: "trees"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TreeTransport {
    /// The implicit upwind sweep (default): every vessel piece, the part of a segment within a
    /// voxel, is a cell of the transport's sweep with the tissue's cells, so a piece is a mixing
    /// tank of the time step.
    #[default]
    Sweep,
    /// Compartment equations: every vessel segment is one well-mixed compartment, `V du/dt =
    /// sum of Q_in (c_in - u)` with the flows of the perfusion, integrated beside the sweep of
    /// the tissue by an implicit method of order 5 (`crates/vascular`). The trees exchange with
    /// the tissue at the pieces of their terminals, which stay cells of the sweep with their
    /// wells: the amounts which leave a tree in a step enter the sweep in it, and the amounts
    /// the sweep hands to a tree enter it. On the CPU.
    Compartments,
}

impl TreeTransport {
    fn is_sweep(&self) -> bool {
        *self == Self::Sweep
    }
}

/// How the transport samples the prescribed concentration of incoming blood.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InflowSampling {
    /// Evaluate each table at the end of the transport step (default).
    #[default]
    StepEnd,
    /// Integrate the piecewise-linear table over each step and divide by its
    /// duration. Vessel trees only. Every table must cover the entire run.
    StepMean,
}

impl InflowSampling {
    fn is_step_end(&self) -> bool {
        *self == Self::StepEnd
    }
}

/// The concentration of a field at an inflow tag over time: piecewise linear between the points,
/// constant before the first and after the last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inflow {
    /// The inflow tag: `A_terminal` or `P_terminal` with beads, `A_root` or `P_root` with
    /// trees.
    pub tag: String,
    /// Id of a field of the study.
    pub field: String,
    /// `[time s, concentration mM]` pairs, at least one, the times >= 0 and strictly increasing,
    /// the concentrations >= 0.
    #[schemars(length(min = 1))]
    pub points: Vec<[f64; 2]>,
}

/// The step in s of the time courses of the totals of a voxel study without `voxel.curve_dt`
/// and without cells.
pub const DEFAULT_CURVE_DT: f64 = 1.0;

/// A one-way response grid driven by a separate result/5 blood field.
/// The study scene is the global vessel geometry. Only the cellular grid
/// uses these bounds and this voxel edge.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoiSpec {
    #[schemars(extend("const" = "roi/1"))]
    pub version: String,
    /// Relative to the configuration file.
    pub study: std::path::PathBuf,
    pub bounds_um: [[f64; 3]; 2],
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub voxel_um: f64,
    pub field: String,
}

pub fn schema_roi() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(RoiSpec)).expect("schema is JSON")
}

/// How patch clearance affects the transported phase.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExclusiveCoupling {
    /// Vacancies fill with mobile fluid and drive a transient Darcy correction.
    #[default]
    Dynamic,
    /// Perfused blood volume and vessel flows stay fixed. Vacancies are extravascular.
    FixedVascular,
}

impl ExclusiveCoupling {
    fn is_dynamic(&self) -> bool {
        *self == Self::Dynamic
    }
}

/// Exclusive HCC patches with SBML hazards and a fixed physical event clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExclusiveOptions {
    #[serde(default, skip_serializing_if = "ExclusiveCoupling::is_dynamic")]
    pub coupling: ExclusiveCoupling,
    #[schemars(extend("const" = "exclusive/1"))]
    pub version: String,
    pub seed: u32,
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub step_s: f64,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub tumor_fraction: f64,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub resistant_fraction: f64,
    pub center_um: [f64; 3],
    #[schemars(extend("items" = {"type":"number", "exclusiveMinimum":0}))]
    pub semiaxes_um: [f64; 3],
    #[serde(default)]
    pub rotation_deg: [f64; 3],
}

/// Both transport halves of one cell split must consist of whole steps.
fn whole_transport_halves(split: f64, dt: f64) -> bool {
    let k = (split / (2.0 * dt)).round();
    k >= 1.0 && (split - 2.0 * k * dt).abs() <= 1e-9 * split.abs()
}

impl ExclusiveOptions {
    fn validate(&self, time: &TimeSpec, cells: Option<&CellsSpec>) -> Result<(), ContractError> {
        let aligned = |t: f64| {
            let n = t / self.step_s;
            n.is_finite() && (n - n.round()).abs() <= 1e-9
        };
        if self.version != "exclusive/1"
            || !self.step_s.is_finite()
            || self.step_s <= 0.0
            || !self.tumor_fraction.is_finite()
            || !(0.0..=1.0).contains(&self.tumor_fraction)
            || !self.resistant_fraction.is_finite()
            || !(0.0..=1.0).contains(&self.resistant_fraction)
            || !self
                .center_um
                .iter()
                .chain(&self.rotation_deg)
                .all(|x| x.is_finite())
            || !self.semiaxes_um.iter().all(|x| x.is_finite() && *x > 0.0)
        {
            return Err(invalid("voxel.exclusive needs exclusive/1, finite geometry, positive step_s and fractions in [0,1]".into()));
        }
        let Some(cells) = cells else {
            return Err(invalid(
                "voxel.exclusive requires an SBML cell model".into(),
            ));
        };
        if time.adaptive
            || time.outputs.first() != Some(&0.0)
            || !aligned(time.end)
            || !time.outputs.iter().all(|&t| aligned(t))
            || (cells.split_step - self.step_s).abs() > 1e-9
            || !whole_transport_halves(self.step_s, time.dt)
            || (self.coupling == ExclusiveCoupling::Dynamic
                && (time.dt - self.step_s / 2.0).abs() > 1e-9)
        {
            return Err(invalid("voxel.exclusive requires fixed steps, output zero, output/end times aligned with step_s, cells.split_step=step_s and time.dt=step_s/2 (fixed_vascular also allows an integer number of transport steps per half)".into()));
        }
        Ok(())
    }
}

/// The options of the voxel engine (`voxel` of a study), for a scene of `format: "voxels"` or
/// `"lobules"`: the finite elements refuse them ([`check_fem`]), and a study with them runs on
/// the voxel engine ([`runs_on_voxels`]).
///
/// Where the voxel engine takes its conditions from: pressures from `perfusion.boundaries` by
/// the tags of [`VoxelTerminals`] (a lobules scene: its portal and central walls); the inflow
/// concentration of a field from its `inflow` table for the tag, or else from the field's
/// constant `dirichlet` boundary on that tag. The step of the transport is the study's
/// `time.dt`, at any length (its diffusion is implicit).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoxelOptions {
    /// Opt-in exclusive patch dynamics, with a specified transport coupling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive: Option<ExclusiveOptions>,
    /// Read-only signals evaluated between synchronized cell steps on an avascular grid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neighborhoods: Vec<Neighborhood>,
    /// Avascular fields whose total transport flux density is written along x, y and z.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fluxes: Vec<String>,
    /// Extra images of dimensionless SBML assignment-rule parameters, evaluated on the CPU.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cell_outputs: Vec<String>,
    /// Spatial starts for dimensionless cell states, at most one per id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initial_states: Vec<InitialState>,
    /// The edge in um of the voxels of a lobules scene's grid, finite and > 0: required with a
    /// lobules scene, refused with a voxels scene, which sets its edge in `mesh.voxel_um`
    /// ([`check_voxels`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub voxel_um: Option<f64>,
    /// The precision of the states on a GPU, `single` (default) or `double`.
    #[serde(default)]
    pub precision: Precision,
    /// How the fields are carried along the vessel trees, `sweep` (default) or `compartments`
    /// ([`TreeTransport`]); `compartments` with a voxels scene with `terminals: "trees"` on the
    /// CPU alone.
    #[serde(default, skip_serializing_if = "TreeTransport::is_sweep")]
    pub trees: TreeTransport,
    /// Sampling of tabulated inflows, default step_end.
    #[serde(default, skip_serializing_if = "InflowSampling::is_step_end")]
    pub inflow_sampling: InflowSampling,
    /// Inflow concentrations over time, at most one per tag and field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inflow: Vec<Inflow>,
    /// The images of the store written at each output time and the finest level each is
    /// written from ([`ImageOutput`]): image `i` at output time `t` from the least `level` of
    /// the entries that hold both, to the coarsest level; no entry holds them, not written at
    /// `t` (NaN, its ranges `null`). Empty (default): every image at every output time from
    /// level 0. `mri` and `ct` from at most `mri.level`, so the MRI volume is there wherever
    /// `mri` is written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageOutput>,
    /// The mantissa bits kept of each value of the float images of `fields/` (1 to 23 of the 23
    /// of a single-precision float, rounded to nearest), so that the bytes compress: a relative
    /// error of at most `2^-(bits + 1)` per value, the store's chunks then byte-shuffled before
    /// zstd. Absent (default): the values as computed, exact, without the shuffle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 23))]
    pub image_bits: Option<u32>,
    /// The movie of the store ([`MovieOutput`]): images as 8 or 16 bit integers at movie times
    /// of their own, denser than `time.outputs`, for playback. Absent (default): none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movie: Option<MovieOutput>,
    /// The step in s of the time courses of the totals (amounts, inflow, outflow), must be > 0
    /// and give at most a million curve times over `time.end` ([`CURVE_TIMES_LIMIT`]); with
    /// cells a whole multiple of `cells.split_step`, so that no curve time cuts a split step.
    /// Absent: `cells.split_step` with cells, else [`DEFAULT_CURVE_DT`] ([`Study::curve_dt`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub curve_dt: Option<f64>,
    /// Boxes of the grid whose totals the run reports besides the whole grid's `all`, at most a
    /// thousand ([`REGIONS_LIMIT`]): each id non-empty, not `all`, free of `/` and `.`, and given
    /// once; each box holds a voxel centre.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = REGIONS_LIMIT))]
    pub regions: Vec<VoxelRegion>,
    /// The MRI protocol: the signal image of the run and its curves per region. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mri: Option<MriProtocol>,
    /// The CT protocol: the attenuation image of the run and its curves per region. Absent:
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ct: Option<CtProtocol>,
}

/// An entry of `voxel.images`: the images it writes, at which output times and from which level
/// of the result pyramid on ([`VoxelOptions::images`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageOutput {
    /// The images, at least one, each a field id of the study, `mri` (with `voxel.mri`), `ct`
    /// (with `voxel.ct`) or `cells.<state>` (with `cells`, a species state the cells store).
    /// Absent: every image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub images: Option<Vec<String>>,
    /// The output times, at least one, each one of `time.outputs`, strictly increasing. Absent:
    /// every output time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub times: Option<Vec<f64>>,
    /// The finest level written, 0 (default, the voxel grid) up to the coarsest level of the
    /// grid ([`level_dims`]).
    #[serde(default)]
    pub level: u32,
}

/// The most movie times of a study ([`MovieOutput::times`]).
pub const MOVIE_TIMES_LIMIT: usize = 100_000;

/// `voxel.movie`: images of the run written as unsigned integers at the movie times, the group
/// `movie/` of the store. A value is stored on a linear scale between the least and the greatest
/// finite value of its image at its time and level (the array's attribute `range`), 0 where the
/// image has none, so an image costs a byte or two per voxel before compression and its error
/// is at most half a step of the scale: `1/508` of the range with 8 bits, `1/131068` with 16.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MovieOutput {
    /// The images, at least one, as those of [`ImageOutput::images`]. Absent: every image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub images: Option<Vec<String>>,
    /// The movie times as spans, at least one ([`MovieSpan`]): the first time is 0, each span
    /// steps from the end of the one before it (0 for the first) to its `until`. Each movie
    /// time is a time the run stops at anyway: a whole multiple of the curve step
    /// (`voxel.curve_dt`, [`Study::curve_dt`]) or `time.end`.
    #[schemars(length(min = 1))]
    pub every: Vec<MovieSpan>,
    /// The finest level written, to the coarsest: 0 (default, the voxel grid) up to the
    /// coarsest level of the grid ([`level_dims`]).
    #[serde(default)]
    pub level: u32,
    /// The bits of a stored value, 8 (default) or 16.
    #[serde(default = "default_movie_bits")]
    #[schemars(extend("enum" = [8, 16]))]
    pub bits: u32,
}

/// The default of [`MovieOutput::bits`].
fn default_movie_bits() -> u32 {
    8
}

/// A span of movie times ([`MovieOutput::every`]): a time every `step` up to `until`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MovieSpan {
    /// The end of the span in s, above the end of the span before it, at most `time.end`.
    pub until: f64,
    /// The step in s, > 0, a whole fraction of the span.
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub step: f64,
}

impl MovieOutput {
    /// The movie times in s, ascending from 0: per span of `every` its start plus each whole
    /// multiple of its step, to its `until` (given exactly, not summed).
    pub fn times(&self) -> Vec<f64> {
        let mut times = vec![0.0];
        let mut start = 0.0;
        for span in &self.every {
            let n = ((span.until - start) / span.step).round().max(1.0) as usize;
            times.extend((1..n).map(|k| start + k as f64 * span.step));
            times.push(span.until);
            start = span.until;
        }
        times
    }
}

/// A box of the voxel grid, a region of the totals' and the signals' time courses. A voxel
/// belongs to it where its centre lies in `[min_um, max_um)` on every axis; the whole grid is
/// the implicit region `all`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoxelRegion {
    /// The name of the region: non-empty, not `all`, holding neither `/` nor `.`, unique among
    /// the regions.
    pub id: String,
    /// The lower corner `[x, y, z]` in um, finite and below `max_um` on every axis.
    pub min_um: [f64; 3],
    /// The upper corner `[x, y, z]` in um.
    pub max_um: [f64; 3],
}

/// Gadoxetate's r1 in rat blood at 37 C per field strength: pairs `(field in T, r1 in 1/(mM
/// s))`, transcribed from Table 2 of Ziemian et al. 2021 (NMR Biomed 34:e4401,
/// doi:10.1002/nbm.4401), the row `Blood` (rat blood of Mrp2-knockout rats, measured at 37 +- 3
/// C at 1.41, 1.5, 3, 4.7 and 7 T; the values in L/(mmol s) are the same numbers).
pub const ZIEMIAN_2021_BLOOD_R1: [(f64, f64); 5] =
    [(1.41, 7.5), (1.5, 8.1), (3.0, 6.4), (4.7, 6.4), (7.0, 6.2)];

/// Gadoxetate's r1 in rat bile at 37 C per field strength: pairs `(field in T, r1 in 1/(mM
/// s))`, transcribed from Table 2 of Ziemian et al. 2021 (NMR Biomed 34:e4401,
/// doi:10.1002/nbm.4401), the row `Bile` (ex vivo bile of wild-type rats from the cannulated
/// bile duct, measured at 37 +- 3 C): 5.6 +- 0.4 at 1.41, 1.5 and 3 T, not determined at 4.7 T,
/// 4.3 +- 0.6 at 7 T. The authors find it equal to the urine's and the water's: bile is nearly
/// free of protein, so gadoxetate is unbound in it. No r1 in human bile is measured; its
/// plausible range is 4.5 to 6. For comparison, human whole blood at 37 C has 7.2 at 1.5 T and
/// 5.5 at 3 T (Shen et al. 2015, Invest Radiol 50:330-338, doi:10.1097/RLI.0000000000000132).
pub const ZIEMIAN_2021_BILE_R1: [(f64, f64); 4] = [(1.41, 5.6), (1.5, 5.6), (3.0, 5.6), (7.0, 4.3)];

/// The relaxivity r1 of the cell model's gadoxetate in the tissue's compartments, in 1/(mM s):
/// the model's `r1_ged`.
pub const GADOXETATE_R1_CELLS: f64 = 14.6;

fn default_mri_tr_s() -> f64 {
    0.1
}
fn default_mri_te_s() -> f64 {
    0.005
}
fn default_mri_flip_deg() -> f64 {
    80.0
}
fn default_mri_m0() -> f64 {
    1.0
}
fn default_mri_t1_s() -> f64 {
    0.55
}
fn default_mri_t2s_s() -> f64 {
    0.045
}

/// The protocol of a spoiled gradient echo signal of the tissue: the sequence, the tissue's
/// relaxation without agent and the relaxivities of each agent in each compartment. Defaults are
/// the gadoxetate model's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MriProtocol {
    /// The level of the result pyramid the signal is computed on, 0 (default, the voxel grid) up
    /// to the coarsest level of the grid ([`level_dims`]).
    #[serde(default)]
    pub level: u32,
    /// The field strength in T, one of the strengths of [`ZIEMIAN_2021_BLOOD_R1`]: the blood's
    /// r1 of every agent without `r1.blood` and the bile's ([`ZIEMIAN_2021_BILE_R1`]) of every
    /// agent without `r1.bile`. Required where an agent leaves the r1 of its phase out, and for
    /// the bile's one of the bile table's strengths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_t: Option<f64>,
    /// The repetition time in s, finite and > 0 (default 0.1).
    #[serde(default = "default_mri_tr_s")]
    pub tr_s: f64,
    /// The echo time in s, finite and > 0 (default 0.005).
    #[serde(default = "default_mri_te_s")]
    pub te_s: f64,
    /// The flip angle in degrees, in (0, 180) (default 80).
    #[serde(default = "default_mri_flip_deg")]
    pub flip_deg: f64,
    /// The proton density, finite and > 0 (default 1).
    #[serde(default = "default_mri_m0")]
    pub m0: f64,
    /// The T1 in s of the tissue without agent, finite and > 0 (default 0.55).
    #[serde(default = "default_mri_t1_s")]
    pub t1_s: f64,
    /// The T2* in s of the tissue without agent, finite and > 0 (default 0.045).
    #[serde(default = "default_mri_t2s_s")]
    pub t2s_s: f64,
    /// The agents, each a field of the study with its relaxivities, at most one per field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<MriAgent>,
}

impl Default for MriProtocol {
    fn default() -> Self {
        Self {
            level: 0,
            field_t: None,
            tr_s: default_mri_tr_s(),
            te_s: default_mri_te_s(),
            flip_deg: default_mri_flip_deg(),
            m0: default_mri_m0(),
            t1_s: default_mri_t1_s(),
            t2s_s: default_mri_t2s_s(),
            agents: Vec::new(),
        }
    }
}

impl MriProtocol {
    /// Gadoxetate's r1 in blood at `field_t` from [`ZIEMIAN_2021_BLOOD_R1`], in 1/(mM s); `None`
    /// where `field_t` is absent or not one of the table's strengths.
    pub fn blood_r1(&self) -> Option<f64> {
        self.r1_of(&ZIEMIAN_2021_BLOOD_R1)
    }

    /// Gadoxetate's r1 in bile at `field_t` from [`ZIEMIAN_2021_BILE_R1`], in 1/(mM s); `None`
    /// where `field_t` is absent or not one of the table's strengths (4.7 T among them).
    pub fn bile_r1(&self) -> Option<f64> {
        self.r1_of(&ZIEMIAN_2021_BILE_R1)
    }

    /// The r1 of `table` at `field_t`.
    fn r1_of(&self, table: &[(f64, f64)]) -> Option<f64> {
        let t = self.field_t?;
        (table.iter())
            .find(|&&(field, _)| field == t)
            .map(|&(_, r1)| r1)
    }
}

/// A field as an MRI contrast agent. The field's phase decides its compartments: a field of the
/// blood phase is in the blood, the lumen of the trees A, P and V and (a cells' field) the
/// cells; a field of the bile phase in the bile and the lumen of the tree B.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MriAgent {
    /// Id of a field of the study.
    pub field: String,
    /// The species of the cell model whose amount in the cells is the agent's concentration
    /// there: required for each field of the blood phase the cells couple to (`cells.species`),
    /// refused for every other field (a field of the bile phase included) and without `cells`;
    /// a species state in `cells.volumes.cells`, checked when the model loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_species: Option<String>,
    /// The r1 in 1/(mM s) per compartment of the field's phase: `blood`, `lumen` and `cells`
    /// for a field of the blood phase, `bile` and `lumen` for a field of the bile phase (each
    /// other one refused). Defaults, gadoxetate's for every agent: cells
    /// [`GADOXETATE_R1_CELLS`], blood the blood table's at `field_t`
    /// ([`MriProtocol::blood_r1`]), bile the bile table's at `field_t`
    /// ([`MriProtocol::bile_r1`]), lumen the blood's or the bile's. A study of another agent
    /// gives its own `blood` or `bile`.
    #[serde(default)]
    pub r1: Shares,
    /// The r2* in 1/(mM s) per compartment of the field's phase, as `r1`. Default 0 in each: the
    /// model fixes T2*.
    #[serde(default)]
    pub r2s: Shares,
}

/// A value per compartment of a voxel: the blood of its tissue, the lumen of its vessels, its
/// cells and the bile of its tissue; each absent one takes its default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shares {
    /// In the blood of the tissue, for a field of the blood phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blood: Option<f64>,
    /// In the lumen of the vessels: of A, P and V for a field of the blood phase, of B for a
    /// field of the bile phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lumen: Option<f64>,
    /// In the cells, for a field of the blood phase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cells: Option<f64>,
    /// In the bile of the tissue, for a field of the bile phase; default for `r1` gadoxetate's
    /// measured in bile at `field_t` ([`MriProtocol::bile_r1`]), and 0 for `r2s`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bile: Option<f64>,
}

/// The protocol of a CT attenuation image: the tissue's attenuation without agent and what each
/// agent adds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CtProtocol {
    /// The attenuation in HU of the tissue without agent, finite.
    pub hu0: f64,
    /// The agents, each a field of the study with its attenuation per concentration, at most one
    /// per field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<CtAgent>,
}

/// A field as a CT contrast agent, of a field of the blood phase: `k` holds no share in bile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CtAgent {
    /// Id of a field of the study, of the blood phase.
    pub field: String,
    /// The species of the cell model whose amount in the cells is the agent's concentration
    /// there, as for [`MriAgent::cell_species`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_species: Option<String>,
    /// The attenuation in HU per mM in the blood, the lumen and the cells, finite.
    pub k: [f64; 3],
}

impl VoxelOptions {
    /// The checks of `voxel` that need the study alone: the numbers, the fields the inflow
    /// tables name and the output times. Its tags are checked against the scene by
    /// [`check_voxels`].
    pub(crate) fn validate(
        &self,
        fields: &[FieldSpec],
        time: &TimeSpec,
        cells: Option<&CellsSpec>,
    ) -> Result<(), ContractError> {
        if let Some(exclusive) = &self.exclusive {
            exclusive.validate(time, cells)?;
            if !self.neighborhoods.is_empty() || !self.initial_states.is_empty() {
                return Err(invalid("voxel.exclusive owns its cellular state map and cannot combine with initial_states or neighborhoods".into()));
            }
        }
        let mut targets = HashSet::new();
        for (i, n) in self.neighborhoods.iter().enumerate() {
            let at = format!("voxel.neighborhoods[{i}]");
            let Some(cells) = cells else {
                return Err(invalid(format!("{at} requires cells")));
            };
            if n.occupancy.is_empty() {
                return Err(invalid(format!("{at}.occupancy must name an SBML state")));
            }
            for id in n.targets() {
                if id.is_empty()
                    || !targets.insert(id)
                    || cells.parameters.iter().any(|p| p.id == *id)
                {
                    return Err(invalid(format!(
                        "{at}: '{id}' must be a unique input distinct from cells.parameters"
                    )));
                }
            }
            match n.operator {
                NeighborhoodOperator::FaceContact if n.radius_um.is_some() => {
                    return Err(invalid(format!("{at}: face_contact takes no radius_um")));
                }
                NeighborhoodOperator::RadiusMean => {
                    if !n.radius_um.is_some_and(|r| r.is_finite() && r > 0.0) {
                        return Err(invalid(format!(
                            "{at}: radius_mean requires finite radius_um > 0"
                        )));
                    }
                    if !n.blocked_faces.is_empty() {
                        return Err(invalid(format!(
                            "{at}: radius_mean cannot use blocked_faces"
                        )));
                    }
                }
                _ => {}
            }
        }
        let mut ids = HashSet::new();
        for (i, id) in self.fluxes.iter().enumerate() {
            if !fields.iter().any(|f| f.id == *id) || !ids.insert(id) {
                return Err(invalid(format!(
                    "voxel.fluxes[{i}] must name a unique field of the study, got '{id}'"
                )));
            }
        }
        let mut ids = HashSet::new();
        for (i, id) in self.cell_outputs.iter().enumerate() {
            if cells.is_none() || id.is_empty() || !ids.insert(id) {
                return Err(invalid(format!(
                    "voxel.cell_outputs[{i}] needs cells and a unique nonempty assignment id"
                )));
            }
        }
        let mut ids = HashSet::new();
        for (i, start) in self.initial_states.iter().enumerate() {
            if cells.is_none() || start.id.is_empty() || !ids.insert(&start.id) {
                return Err(invalid(format!(
                    "voxel.initial_states[{i}] needs cells and a unique nonempty state id"
                )));
            }
            let positive = |length: f64| length.is_finite() && length > 0.0;
            let valid = match start.shape {
                InitialShape::Sphere { radius_um } => positive(radius_um),
                InitialShape::Ellipsoid {
                    semiaxes_um,
                    rotation_deg,
                } => {
                    semiaxes_um.into_iter().all(positive)
                        && rotation_deg.into_iter().flatten().all(f64::is_finite)
                }
            };
            if !(valid
                && start.center_um.iter().all(|x| x.is_finite())
                && start.inside.is_finite()
                && start.outside.is_finite())
            {
                return Err(invalid(format!(
                    "voxel.initial_states[{i}] needs finite values and positive radius_um or semiaxes_um"
                )));
            }
        }
        if let Some(voxel_um) = self.voxel_um {
            check_voxel_um(voxel_um)?;
        }
        if let Some(curve_dt) = self.curve_dt {
            if !(curve_dt.is_finite() && curve_dt > 0.0) {
                return Err(invalid(format!(
                    "voxel.curve_dt must be finite and > 0, got {curve_dt}"
                )));
            }
            check_curve_times(curve_dt, time.end)?;
        }
        if self.inflow_sampling == InflowSampling::StepMean && self.inflow.is_empty() {
            return Err(invalid(
                "voxel.inflow_sampling step_mean needs voxel.inflow tables".into(),
            ));
        }
        let mut pairs = HashSet::new();
        for (n, inflow) in self.inflow.iter().enumerate() {
            let at = format!(
                "voxel.inflow[{n}] (tag '{}', field '{}')",
                inflow.tag, inflow.field
            );
            if !fields.iter().any(|f| f.id == inflow.field) {
                let ids: Vec<&str> = fields.iter().map(|f| f.id.as_str()).collect();
                return Err(invalid(format!(
                    "{at}: the study has no field '{}', its fields are [{}]",
                    inflow.field,
                    ids.join(", ")
                )));
            }
            if phase_of(fields, &inflow.field) == Some(Phase::Bile) {
                return Err(invalid(format!(
                    "{at}: a field of the bile phase has no inflow, its one boundary is the \
                     outflow at B_root"
                )));
            }
            if !pairs.insert((inflow.tag.as_str(), inflow.field.as_str())) {
                return Err(invalid(format!(
                    "{at}: a second table for the same tag and field"
                )));
            }
            if inflow.points.is_empty() {
                return Err(invalid(format!("{at}: points must not be empty")));
            }
            if self.inflow_sampling == InflowSampling::StepMean
                && (inflow.points[0][0] != 0.
                    || inflow.points[inflow.points.len() - 1][0] < time.end)
            {
                return Err(invalid(format!(
                    "{at}: step_mean needs a table from time 0 through time.end ({} s)",
                    time.end
                )));
            }
            for &[t, c] in &inflow.points {
                if !(t.is_finite() && t >= 0.0 && c.is_finite() && c >= 0.0) {
                    return Err(invalid(format!(
                        "{at}: a point [{t}, {c}] must have a finite time >= 0 and a finite \
                         concentration >= 0"
                    )));
                }
            }
            if let Some(w) = inflow.points.windows(2).find(|w| w[0][0] >= w[1][0]) {
                return Err(invalid(format!(
                    "{at}: the times must be strictly increasing, got {} after {}",
                    w[1][0], w[0][0]
                )));
            }
        }
        if let Some(bits) = self.image_bits
            && !(1..=23).contains(&bits)
        {
            return Err(invalid(format!(
                "voxel.image_bits must be 1 to 23, the mantissa bits kept of a \
                 single-precision value, got {bits}"
            )));
        }
        self.validate_images(fields, time, cells)?;
        self.validate_observation(fields, cells)
    }

    /// The checks of `images` that need the study alone: each time one of `time.outputs`,
    /// strictly increasing, and each image one the run makes: a field id, `mri` with
    /// `voxel.mri`, `ct` with `voxel.ct`, `cells.<state>` with `cells` (the state against the
    /// cell model as it loads). The levels against the grid: [`check_voxels`].
    fn validate_images(
        &self,
        fields: &[FieldSpec],
        time: &TimeSpec,
        cells: Option<&CellsSpec>,
    ) -> Result<(), ContractError> {
        // Each entry selects an image at a time: its lists are not empty (an absent list is
        // every image or every output time, and `time.outputs` holds a time), and each of
        // their names is an image of the run and each time an output time. So the entries
        // together select an image at some time, and a run writes images.
        for (k, entry) in self.images.iter().enumerate() {
            let at = format!("voxel.images[{k}]");
            for (list, empty) in [
                ("images", entry.images.as_ref().is_some_and(Vec::is_empty)),
                ("times", entry.times.as_ref().is_some_and(Vec::is_empty)),
            ] {
                if empty {
                    return Err(invalid(format!(
                        "{at}.{list} must not be empty: it would select no image at any time \
                         (leave it out for every {})",
                        if list == "images" {
                            "image"
                        } else {
                            "output time"
                        }
                    )));
                }
            }
            if let Some(times) = &entry.times {
                if let Some(&t) = times.iter().find(|t| !time.outputs.contains(t)) {
                    return Err(invalid(format!(
                        "{at}.times: {t} is not one of time.outputs {:?}",
                        time.outputs
                    )));
                }
                if let Some(w) = times.windows(2).find(|w| w[0] >= w[1]) {
                    return Err(invalid(format!(
                        "{at}.times must be strictly increasing, got {} after {}",
                        w[1], w[0]
                    )));
                }
            }
            for name in entry.images.iter().flatten() {
                self.check_image_name(&at, name, fields, cells)?;
            }
        }
        Ok(())
    }

    /// Checks that `name`, an image of the list `<at>.images`, is one the run makes: a field
    /// id, `mri` with `voxel.mri`, `ct` with `voxel.ct`, a flux component, `cells.<state>` with
    /// `cells`.
    fn check_image_name(
        &self,
        at: &str,
        name: &str,
        fields: &[FieldSpec],
        cells: Option<&CellsSpec>,
    ) -> Result<(), ContractError> {
        let made = if name == "mri" {
            self.mri.is_some()
        } else if name == "ct" {
            self.ct.is_some()
        } else if let Some(component) = name.strip_prefix("flux.") {
            component.rsplit_once('.').is_some_and(|(id, axis)| {
                matches!(axis, "x" | "y" | "z") && self.fluxes.iter().any(|f| f == id)
            })
        } else if let Some(state) = name.strip_prefix("cells.") {
            cells.is_some() && !state.is_empty()
        } else {
            fields.iter().any(|f| f.id == name)
        };
        if !made {
            let ids: Vec<&str> = fields.iter().map(|f| f.id.as_str()).collect();
            return Err(invalid(format!(
                "{at}.images: '{name}' is no image of the run, whose images are the \
                 fields [{}]{}{}{}",
                ids.join(", "),
                if cells.is_some() {
                    ", cells.<state> per species state the cells store"
                } else {
                    ""
                },
                if self.mri.is_some() { ", mri" } else { "" },
                if self.ct.is_some() { ", ct" } else { "" },
            )));
        }
        Ok(())
    }

    /// The checks of `movie` that need the study alone: its images as those of `images`, its
    /// bits 8 or 16, and its spans: each `until` above the one before and at most `time.end`,
    /// each step > 0 and a whole fraction of its span, at most [`MOVIE_TIMES_LIMIT`] times, and
    /// each time a whole multiple of the curve step `curve_dt` or `time.end`.
    fn validate_movie(
        &self,
        fields: &[FieldSpec],
        time: &TimeSpec,
        cells: Option<&CellsSpec>,
        curve_dt: f64,
    ) -> Result<(), ContractError> {
        let Some(movie) = &self.movie else {
            return Ok(());
        };
        if !matches!(movie.bits, 8 | 16) {
            return Err(invalid(format!(
                "voxel.movie.bits must be 8 or 16, got {}",
                movie.bits
            )));
        }
        if movie.images.as_ref().is_some_and(Vec::is_empty) {
            return Err(invalid(
                "voxel.movie.images must not be empty (leave it out for every image)".into(),
            ));
        }
        for name in movie.images.iter().flatten() {
            self.check_image_name("voxel.movie", name, fields, cells)?;
        }
        if movie.every.is_empty() {
            return Err(invalid(
                "voxel.movie.every must hold a span: {\"until\", \"step\"}".into(),
            ));
        }
        let (mut start, mut count) = (0.0, 1usize);
        for (k, span) in movie.every.iter().enumerate() {
            let at = format!("voxel.movie.every[{k}]");
            let MovieSpan { until, step } = *span;
            if !(step.is_finite() && step > 0.0) {
                return Err(invalid(format!(
                    "{at}.step must be finite and > 0, got {step}"
                )));
            }
            if !(until.is_finite() && until > start && until <= time.end) {
                return Err(invalid(format!(
                    "{at}.until must be above {start} (the end of the span before it) and at \
                     most time.end {}, got {until}",
                    time.end
                )));
            }
            let steps = (until - start) / step;
            if (steps - steps.round()).abs() > 1e-9 * steps.max(1.0) || steps.round() < 1.0 {
                return Err(invalid(format!(
                    "{at}.step {step} must be a whole fraction of its span from {start} to \
                     {until}"
                )));
            }
            count = count.saturating_add(steps.round() as usize);
            if count > MOVIE_TIMES_LIMIT {
                return Err(invalid(format!(
                    "voxel.movie.every gives more than {MOVIE_TIMES_LIMIT} movie times"
                )));
            }
            start = until;
        }
        for t in movie.times() {
            let k = t / curve_dt;
            if (k - k.round()).abs() > 1e-9 * k.max(1.0) && t != time.end {
                return Err(invalid(format!(
                    "voxel.movie.every: the movie time {t} is no whole multiple of the curve \
                     step {curve_dt} (voxel.curve_dt, by default cells.split_step with cells) \
                     and not time.end: the run stops at the curve times alone"
                )));
            }
        }
        Ok(())
    }

    /// The checks of `regions`, `mri` and `ct` that need the study alone.
    fn validate_observation(
        &self,
        fields: &[FieldSpec],
        cells: Option<&CellsSpec>,
    ) -> Result<(), ContractError> {
        if self.regions.len() > REGIONS_LIMIT {
            return Err(invalid(format!(
                "voxel.regions: at most {REGIONS_LIMIT} regions, got {}",
                self.regions.len()
            )));
        }
        let mut ids = HashSet::new();
        for (n, r) in self.regions.iter().enumerate() {
            let at = format!("voxel.regions[{n}] '{}'", r.id);
            if r.id.is_empty() || r.id == "all" || r.id.contains(['/', '.']) {
                return Err(invalid(format!(
                    "{at}: the id must be non-empty, not 'all' (the whole grid) and hold neither \
                     '/' nor '.'"
                )));
            }
            if !ids.insert(r.id.as_str()) {
                return Err(invalid(format!("{at}: a second region of the same id")));
            }
            for (a, axis) in ["x", "y", "z"].into_iter().enumerate() {
                let (lo, hi) = (r.min_um[a], r.max_um[a]);
                if !(lo.is_finite() && hi.is_finite() && lo < hi) {
                    return Err(invalid(format!(
                        "{at}: min_um must be finite and below max_um on {axis}, got {lo} and {hi}"
                    )));
                }
            }
        }
        // The links of the blood phase, the fields whose agents the cells hold.
        let coupled: Vec<(usize, &str)> = cells.map_or_else(Vec::new, |c| {
            (c.species.iter().enumerate())
                .filter(|(_, l)| phase_of(fields, &l.field) == Some(Phase::Blood))
                .map(|(i, l)| (i, l.field.as_str()))
                .collect()
        });
        let link_of = |field: &str| coupled.iter().find(|&&(_, f)| f == field).map(|&(i, _)| i);
        let coupled_list = (coupled.iter())
            .map(|(i, f)| format!("cells.species[{i}].field '{f}'"))
            .collect::<Vec<_>>()
            .join(", ");
        // The checks of every agent; returns the phase of its field.
        let agent_checks = |key: &str,
                            n: usize,
                            field: &str,
                            cell_species: &Option<String>,
                            agents: &mut HashSet<String>|
         -> Result<Phase, ContractError> {
            let at = format!("voxel.{key}.agents[{n}] (field '{field}')");
            let Some(phase) = phase_of(fields, field) else {
                let ids: Vec<&str> = fields.iter().map(|f| f.id.as_str()).collect();
                return Err(invalid(format!(
                    "{at}: the study has no field '{field}', its fields are [{}]",
                    ids.join(", ")
                )));
            };
            if !agents.insert(field.to_string()) {
                return Err(invalid(format!(
                    "{at}: a second agent of the same field, whose terms would add: give one \
                     agent per field"
                )));
            }
            if phase == Phase::Bile {
                if cell_species.is_some() {
                    return Err(not_of_phase(key, n, field, phase, "cell_species"));
                }
                return Ok(phase);
            }
            match (cell_species, cells, link_of(field)) {
                (Some(_), None, _) => Err(invalid(format!(
                    "{at}: cell_species is given but the study has no cells"
                ))),
                (None, Some(_), Some(i)) => Err(invalid(format!(
                    "{at}: the field is one the cells take up (cells.species[{i}].field): \
                     cell_species names the species whose amount in the cells is its \
                     concentration there"
                ))),
                (Some(_), Some(_), None) => Err(invalid(format!(
                    "{at}: cell_species is given, but only an agent of a field the cells take up \
                     ({coupled_list}) has one: the cells hold the agents of those fields alone"
                ))),
                _ => Ok(phase),
            }
        };
        if let Some(mri) = &self.mri {
            for (what, v) in [
                ("tr_s", mri.tr_s),
                ("te_s", mri.te_s),
                ("t1_s", mri.t1_s),
                ("t2s_s", mri.t2s_s),
                ("m0", mri.m0),
            ] {
                if !(v.is_finite() && v > 0.0) {
                    return Err(invalid(format!(
                        "voxel.mri.{what} must be finite and > 0, got {v}"
                    )));
                }
            }
            if !(mri.flip_deg > 0.0 && mri.flip_deg < 180.0) {
                return Err(invalid(format!(
                    "voxel.mri.flip_deg must be in (0, 180), got {}",
                    mri.flip_deg
                )));
            }
            let strengths = || {
                ZIEMIAN_2021_BLOOD_R1
                    .iter()
                    .map(|(t, _)| t.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if let Some(t) = mri.field_t
                && !ZIEMIAN_2021_BLOOD_R1.iter().any(|&(f, _)| f == t)
            {
                return Err(invalid(format!(
                    "voxel.mri.field_t {t} is no field strength of the blood r1 table (Ziemian \
                     et al. 2021), which has [{}] T",
                    strengths()
                )));
            }
            let mut agents = HashSet::new();
            for (n, a) in mri.agents.iter().enumerate() {
                let phase = agent_checks("mri", n, &a.field, &a.cell_species, &mut agents)?;
                // The shares of the other phase's compartments.
                for (what, shares) in [("r1", &a.r1), ("r2s", &a.r2s)] {
                    let other = match phase {
                        Phase::Blood => vec![("bile", shares.bile)],
                        Phase::Bile => vec![("blood", shares.blood), ("cells", shares.cells)],
                    };
                    if let Some((compartment, _)) = other.iter().find(|(_, v)| v.is_some()) {
                        let key = format!("{what}.{compartment}");
                        return Err(not_of_phase("mri", n, &a.field, phase, &key));
                    }
                }
                let (own, own_r1) = match phase {
                    Phase::Blood => ("blood", a.r1.blood),
                    Phase::Bile => ("bile", a.r1.bile),
                };
                if mri.field_t.is_none() && own_r1.is_none() {
                    return Err(invalid(format!(
                        "voxel.mri.field_t is absent while voxel.mri.agents[{n}].r1.{own} is: \
                         give field_t, one of [{}] T, or r1.{own}",
                        strengths()
                    )));
                }
                if phase == Phase::Bile
                    && own_r1.is_none()
                    && let Some(t) = mri.field_t
                    && mri.bile_r1().is_none()
                {
                    let measured = (ZIEMIAN_2021_BILE_R1.iter())
                        .map(|(t, _)| t.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(invalid(format!(
                        "voxel.mri.agents[{n}].r1.bile is absent, and gadoxetate's r1 in bile is \
                         not measured at voxel.mri.field_t {t} (Ziemian et al. 2021 measured it \
                         at [{measured}] T): give r1.bile"
                    )));
                }
                for (what, shares) in [("r1", &a.r1), ("r2s", &a.r2s)] {
                    for v in [shares.blood, shares.lumen, shares.cells, shares.bile]
                        .into_iter()
                        .flatten()
                    {
                        if !v.is_finite() {
                            return Err(invalid(format!(
                                "voxel.mri.agents[{n}].{what} must be finite, got {v}"
                            )));
                        }
                    }
                }
            }
        }
        if let Some(ct) = &self.ct {
            if !ct.hu0.is_finite() {
                return Err(invalid(format!(
                    "voxel.ct.hu0 must be finite, got {}",
                    ct.hu0
                )));
            }
            let mut agents = HashSet::new();
            for (n, a) in ct.agents.iter().enumerate() {
                let phase = agent_checks("ct", n, &a.field, &a.cell_species, &mut agents)?;
                if phase == Phase::Bile {
                    return Err(not_of_phase("ct", n, &a.field, phase, "k"));
                }
                if let Some(v) = a.k.iter().find(|v| !v.is_finite()) {
                    return Err(invalid(format!(
                        "voxel.ct.agents[{n}].k must be finite, got {v}"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Checks a voxel edge `voxel_um` for `voxel.voxel_um`: finite and > 0.
pub(crate) fn check_voxel_um(voxel_um: f64) -> Result<(), ContractError> {
    if voxel_um.is_finite() && voxel_um > 0.0 {
        Ok(())
    } else {
        Err(invalid(format!(
            "voxel.voxel_um must be finite and > 0, got {voxel_um}"
        )))
    }
}

/// The phase of the field `id` of `fields`; `None` where the study has no such field.
fn phase_of(fields: &[FieldSpec], id: &str) -> Option<Phase> {
    fields.iter().find(|f| f.id == id).map(|f| f.phase)
}

/// The refusal of `key` of the agent `n` of the protocol `protocol` (`mri`, `ct`), whose field
/// is of `phase`: the key is for a field of the other phase.
fn not_of_phase(protocol: &str, n: usize, field: &str, phase: Phase, key: &str) -> ContractError {
    let other = match phase {
        Phase::Blood => Phase::Bile,
        Phase::Bile => Phase::Blood,
    };
    invalid(format!(
        "voxel.{protocol}.agents[{n}] (field '{field}', phase {}): {key} is for a field of the {} \
         phase",
        phase.name(),
        other.name()
    ))
}

/// The name of a mesh source in a scene file.
pub(crate) fn format_name(mesh: &MeshSource) -> &'static str {
    match mesh {
        MeshSource::Gmsh { .. } => "gmsh",
        MeshSource::Polygons { .. } => "polygons",
        MeshSource::Lobules(_) => "lobules",
        MeshSource::Vessels(_) => "vessels",
        MeshSource::Voxels(_) => "voxels",
        MeshSource::Avascular { .. } => "avascular",
    }
}

/// Checks a study against its scene for the voxel engine: the scene is a voxel grid or ideal
/// lobules, the study's perfusion, bile and tags are ones the engine runs on it (on a voxel grid
/// as listed below, on lobules [`crate::check_voxel_lobules`]), its fields are ones the
/// transport takes ([`voxel_field`]) and none is named as an array of the store's vessel pieces
/// ([`VESSEL_ARRAYS`]) or of its signals, its cells are ones the engine couples
/// ([`check_voxel_cells`]), and the default `voxel.curve_dt` of a study without one gives
/// at most [`CURVE_TIMES_LIMIT`] curve times. It needs neither the vessel set nor the grid's
/// voxels, so a run checks it before it reads either or touches its outputs.
///
/// On a scene of `mesh.format` `voxels`: no `voxel.voxel_um` (the grid sets its edge in
/// `mesh.voxel_um`); `perfusion` is required, one the engine runs on the grid
/// ([`check_voxel_perfusion`]); a bile section it runs ([`check_voxel_bile`]); a field's
/// boundaries and the tables of `voxel.inflow` on the inflow tags
/// ([`VoxelTerminals::inflow_tags`], `dirichlet` concentrations: the draining tree takes none,
/// and a field of the bile phase none at all); the observation's regions and levels on the grid
/// ([`check_observation_grid`]); cell parameters which are numbers (a voxel grid has no map to
/// tabulate them over). A perfused one-dimensional avascular channel accepts cell parameters
/// over the map `zonation`, measured from the inlet to the outlet along the pressure gradient.
pub fn check_voxels(study: &Study, scene: &Scene) -> Result<(), ContractError> {
    if study
        .voxel
        .as_ref()
        .is_some_and(|v| v.inflow_sampling == InflowSampling::StepMean)
        && !matches!(&scene.mesh, MeshSource::Voxels(spec) if spec.terminals == VoxelTerminals::Trees)
    {
        return Err(invalid(
            "voxel.inflow_sampling step_mean requires vessel trees".into(),
        ));
    }
    if let Some(exclusive) = study.voxel.as_ref().and_then(|v| v.exclusive.as_ref()) {
        match (&scene.mesh, exclusive.coupling) {
            (MeshSource::Avascular { .. }, ExclusiveCoupling::Dynamic) => (),
            (MeshSource::Voxels(spec), ExclusiveCoupling::FixedVascular)
                if spec.terminals == VoxelTerminals::Trees && study.bile.is_none() => (),
            _ => return Err(invalid("voxel.exclusive requires an avascular scene for dynamic coupling or a vessel-tree scene without bile for fixed_vascular coupling".into())),
        }
        if study
            .cells
            .iter()
            .flat_map(|c| &c.parameters)
            .any(|p| p.id == "state_code")
        {
            return Err(invalid(
                "voxel.exclusive owns cells parameter state_code".into(),
            ));
        }
    }
    let compartments =
        (study.voxel.as_ref()).is_some_and(|v| v.trees == TreeTransport::Compartments);
    let trees =
        matches!(&scene.mesh, MeshSource::Voxels(spec) if spec.terminals == VoxelTerminals::Trees);
    if compartments && !trees {
        return Err(invalid(
            "voxel.trees \"compartments\" requires a voxels scene with terminals \"trees\"".into(),
        ));
    }
    if !matches!(scene.mesh, MeshSource::Avascular { .. })
        && study.voxel.as_ref().is_some_and(|v| !v.fluxes.is_empty())
    {
        return Err(invalid("voxel.fluxes requires an avascular scene".into()));
    }
    if !matches!(scene.mesh, MeshSource::Avascular { .. })
        && study
            .voxel
            .as_ref()
            .is_some_and(|v| !v.neighborhoods.is_empty())
    {
        return Err(invalid(
            "voxel.neighborhoods requires an avascular scene".into(),
        ));
    }
    match &scene.mesh {
        MeshSource::Voxels(spec) => check_voxel_grid(study, spec)?,
        MeshSource::Avascular {
            bounds_um,
            voxel_um,
        } => {
            if study.bile.is_some() {
                return Err(invalid("avascular tissue has no bile".into()));
            }
            let dims = grid_dims(*bounds_um, *voxel_um)?;
            let channel = DarcyChannel::from_study(study, dims, *voxel_um)?;
            if let Some(v) = &study.voxel {
                if v.voxel_um.is_some() || !v.inflow.is_empty() {
                    return Err(invalid(
                        "avascular tissue takes mesh.voxel_um and constant concentration boundaries".into(),
                    ));
                }
                for (i, n) in v.neighborhoods.iter().enumerate() {
                    if n.radius_um.is_some_and(|r| r / voxel_um >= 128.0) {
                        return Err(invalid(format!(
                            "voxel.neighborhoods[{i}]: radius_um must be less than 128 voxel widths"
                        )));
                    }
                    let mut faces = HashSet::new();
                    for face in &n.blocked_faces {
                        let axis = face.axis as usize;
                        if face.voxel.iter().zip(dims).any(|(&j, len)| j >= len)
                            || face.voxel[axis] >= dims[axis] - 1
                            || !faces.insert(face)
                        {
                            return Err(invalid(format!(
                                "voxel.neighborhoods[{i}].blocked_faces must name distinct \
                                 interior faces, got {face:?}"
                            )));
                        }
                    }
                }
                check_observation_grid(v, bounds_um[0], *voxel_um, dims)?;
            }
            if channel.is_some() {
                check_voxel_fields(study, |_, _| Ok(()))?;
            } else {
                check_voxel_fields(study, |what, tag| {
                    if tag == "bath" {
                        Ok(())
                    } else {
                        Err(invalid(format!(
                            "{what}: avascular tissue has one boundary, 'bath'"
                        )))
                    }
                })?;
                for f in &study.fields {
                    let valid = match &f.boundaries[..] {
                        [b] => matches!(b.condition, Condition::Dirichlet { value }
                        if value.is_finite() && value >= 0.0),
                        _ => false,
                    };
                    if !valid {
                        return Err(invalid(format!(
                            "field '{}': give one nonnegative dirichlet concentration on 'bath'",
                            f.id
                        )));
                    }
                }
            }
            if channel.is_some_and(|c| c.uses_zonation(study, dims)) {
                check_zonation(study, "zonation")?;
            } else {
                check_unmapped(study)?;
            }
        }
        MeshSource::Lobules(spec) => {
            crate::check_voxel_lobules(study, spec)?;
            // Their tags are the lobules' rule's.
            check_voxel_fields(study, |_, _| Ok(()))?;
        }
        mesh => {
            return Err(invalid(format!(
                "the voxel engine runs a scene of mesh.format voxels or lobules, and this scene \
                 is {}{}",
                format_name(mesh),
                if study.voxel.is_some() {
                    ": the study's voxel options name no voxel grid; leave voxel out to run it on \
                     the finite elements"
                } else {
                    ""
                }
            )));
        }
    }
    // Before the default curve step, the split step with cells: a split step it refuses is named
    // for itself.
    check_voxel_cells(study)?;
    if study.voxel.as_ref().is_none_or(|v| v.curve_dt.is_none()) {
        // The default `curve_dt` against `time.end`; a `curve_dt` the study gives is checked as it
        // loads.
        check_curve_times(study.curve_dt(), study.time.end)?;
    }
    if let Some(voxel) = &study.voxel {
        // After the curve step: the movie times are curve times.
        voxel.validate_movie(
            &study.fields,
            &study.time,
            study.cells.as_ref(),
            study.curve_dt(),
        )?;
    }
    Ok(())
}

/// The checks of each field of a voxel study, in the order of the study: its name is none of the
/// store's arrays of vessel pieces ([`VESSEL_ARRAYS`]) or signals (`mri`, `ct`), the transport
/// takes it ([`voxel_field`]), and `tag` takes each of its boundaries' tags (`what`, `tag`), the
/// scene's rule. [`voxel_field`] comes before the tags: a field of the bile phase is refused any
/// boundary for its phase.
fn check_voxel_fields(
    study: &Study,
    tag: impl Fn(&str, &str) -> Result<(), ContractError>,
) -> Result<(), ContractError> {
    for f in &study.fields {
        // A field's lumen concentrations are `vessels/<field>` of the store, beside the pieces'
        // arrays: refused here, before a run reads the vessel set or removes an earlier run's
        // outputs, as the store's attributes would refuse it after the perfusion.
        if VESSEL_ARRAYS.contains(&f.id.as_str()) {
            return Err(invalid(format!(
                "field '{}': the name of an array of the vessel pieces in the voxel engine's \
                 store, {VESSEL_ARRAYS:?}, beside which vessels/<field> holds a field's lumen \
                 concentrations: name the field otherwise",
                f.id
            )));
        }
        voxel_field(f, study.bile.as_ref())?;
        for b in &f.boundaries {
            tag(&format!("field '{}': boundary", f.id), &b.tag)?;
        }
        if f.id == "mri" || f.id == "ct" {
            return Err(invalid(format!(
                "field '{}': the id is the name of an array of the result's signals (mri, ct): \
                 name the field otherwise (the cells.* arrays clash with none, a field id holds \
                 no '.')",
                f.id
            )));
        }
    }
    Ok(())
}

/// The checks of [`check_voxels`] that a scene of `mesh.format` `voxels`, the grid `spec`, makes
/// of a study, as [`check_voxels`] lists them, its fields' among them ([`check_voxel_fields`]).
fn check_voxel_grid(study: &Study, spec: &VoxelSpec) -> Result<(), ContractError> {
    if study.voxel.as_ref().is_some_and(|v| v.voxel_um.is_some()) {
        return Err(invalid(
            "voxel.voxel_um: a voxels scene sets its voxel edge in mesh.voxel_um".into(),
        ));
    }
    let mode = spec.terminals;
    let inflow_tags = mode.inflow_tags();
    let Some(perfusion) = &study.perfusion else {
        return Err(invalid(format!(
            "a voxels scene is perfused: the study needs a perfusion section with the pressures \
             of [{}]",
            mode.required_pressures().join(", ")
        )));
    };
    check_voxel_perfusion(spec, perfusion)?;
    check_voxel_bile(study, spec)?;
    let inflow_only = |what: &str, tag: &str| {
        if inflow_tags.contains(&tag) {
            Ok(())
        } else {
            Err(invalid(format!(
                "{what}: '{tag}' is no inflow tag of a voxels scene with mesh.terminals \"{}\", \
                 whose inflow tags are [{}]",
                mode.name(),
                inflow_tags.join(", ")
            )))
        }
    };
    check_voxel_fields(study, inflow_only)?;
    if let Some(options) = &study.voxel {
        check_observation_grid(options, spec.bounds_um[0], spec.voxel_um, spec.dims()?)?;
    }
    check_unmapped(study)?;
    for (n, inflow) in study.voxel.iter().flat_map(|v| &v.inflow).enumerate() {
        inflow_only(&format!("voxel.inflow[{n}]"), &inflow.tag)?;
    }
    Ok(())
}

/// A cell parameter and any replacement can read the same generated map.
pub(crate) fn check_zonation(study: &Study, zonation: &str) -> Result<(), ContractError> {
    for (i, p) in study.cells.iter().flat_map(|c| &c.parameters).enumerate() {
        let mut maps: Vec<&str> = p.value.maps().into_iter().collect();
        if let Some(r) = &p.replace {
            maps.push(&r.map);
            maps.extend(r.value.maps());
        }
        if let Some(map) = maps.into_iter().find(|m| *m != zonation) {
            return Err(invalid(format!(
                "cells.parameters[{i}] '{}': map '{map}': the voxel engine takes a number or a \
                 table over the zonation map '{zonation}', at the centre of each voxel",
                p.id
            )));
        }
    }
    Ok(())
}

fn check_unmapped(study: &Study) -> Result<(), ContractError> {
    for (i, p) in study
        .cells
        .iter()
        .flat_map(|c| c.parameters.iter())
        .enumerate()
    {
        if !matches!(p.value, Coefficient::Constant(_)) || p.replace.is_some() {
            return Err(invalid(format!(
                "cells.parameters[{i}] '{}': the voxel engine takes a number on a voxels scene, \
                 which has no map (lobules and perfused 1D channels support zonation)",
                p.id
            )));
        }
    }
    Ok(())
}

/// The checks of `voxel.regions`, `voxel.images` and `voxel.mri.level` against a grid of voxels
/// of edge `voxel_um` from the lower corner `min_um`, `dims` voxels along x, y and z: each
/// region's box holds a voxel centre (on every axis one of `min + (i + 1/2) voxel_um`, in
/// `[min_um, max_um)`), and each level is one of the grid's ([`level_dims`]). [`check_voxels`]
/// runs it for a voxels scene, whose grid the scene states; a run of a lobules scene, once it has
/// built its grid.
pub fn check_observation_grid(
    options: &VoxelOptions,
    min_um: [f64; 3],
    voxel_um: f64,
    dims: [usize; 3],
) -> Result<(), ContractError> {
    for (n, r) in options.regions.iter().enumerate() {
        for (a, axis) in ["x", "y", "z"].into_iter().enumerate() {
            let centre = |i: usize| min_um[a] + (i as f64 + 0.5) * voxel_um;
            if !(0..dims[a]).any(|i| (r.min_um[a]..r.max_um[a]).contains(&centre(i))) {
                return Err(invalid(format!(
                    "voxel.regions[{n}] '{}': the box [{}, {}) um on {axis} holds no voxel \
                     centre of the grid",
                    r.id, r.min_um[a], r.max_um[a]
                )));
            }
        }
    }
    let levels = level_dims(dims).len();
    for (k, entry) in options.images.iter().enumerate() {
        if entry.level as usize >= levels {
            return Err(invalid(format!(
                "voxel.images[{k}].level {} is above the coarsest level {} of the grid ({} x {} \
                 x {} voxels, {levels} levels)",
                entry.level,
                levels - 1,
                dims[0],
                dims[1],
                dims[2]
            )));
        }
    }
    if let Some(movie) = &options.movie
        && movie.level as usize >= levels
    {
        return Err(invalid(format!(
            "voxel.movie.level {} is above the coarsest level {} of the grid ({} x {} x {} \
             voxels, {levels} levels)",
            movie.level,
            levels - 1,
            dims[0],
            dims[1],
            dims[2]
        )));
    }
    if let Some(mri) = &options.mri
        && mri.level as usize >= levels
    {
        return Err(invalid(format!(
            "voxel.mri.level {} is above the coarsest level {} of the grid ({} x {} x {} voxels, \
             {levels} levels)",
            mri.level,
            levels - 1,
            dims[0],
            dims[1],
            dims[2]
        )));
    }
    Ok(())
}

/// Checks the `bile` section of a voxel study against the voxel grid `spec` (none: nothing to
/// check), [`check_bile`]. [`check_voxels`] runs it before it checks the fields ([`voxel_field`],
/// which checks the phases' shares against `fraction`); whether the vessel set has a tree B is
/// known once it is read.
pub fn check_voxel_bile(study: &Study, spec: &VoxelSpec) -> Result<(), ContractError> {
    match &study.bile {
        Some(bile) => check_bile(bile, spec),
        None => Ok(()),
    }
}

/// Checks a study's `bile` against the voxel grid `spec`: the bile drains through the biliary
/// tree, which the beads mode does not simulate; `fraction` in (0, 1); `secretion_per_s`,
/// `viscosity`, `k` and a `terminal_conductance_total_um3_per_s_pa` finite and > 0;
/// `root_pressure_pa` finite; a `terminal_ball_um` of at least a voxel.
pub fn check_bile(bile: &Bile, spec: &VoxelSpec) -> Result<(), ContractError> {
    if spec.terminals == VoxelTerminals::Beads {
        return Err(invalid(
            "bile: the bile phase drains through the biliary tree, which mesh.terminals 'beads' \
             does not simulate: use 'trees'"
                .into(),
        ));
    }
    let f = bile.fraction;
    if !(f > 0.0 && f < 1.0) {
        return Err(invalid(format!("bile.fraction must be in (0, 1), got {f}")));
    }
    let positive = [
        ("secretion_per_s", Some(bile.secretion_per_s)),
        ("viscosity", Some(bile.viscosity)),
        ("k", Some(bile.k)),
        (
            "terminal_conductance_total_um3_per_s_pa",
            bile.terminal_conductance_total_um3_per_s_pa,
        ),
    ];
    for (key, v) in positive {
        if let Some(v) = v
            && !(v.is_finite() && v > 0.0)
        {
            return Err(invalid(format!(
                "bile.{key} must be finite and > 0, got {v}"
            )));
        }
    }
    let p = bile.root_pressure_pa;
    if !p.is_finite() {
        return Err(invalid(format!(
            "bile.root_pressure_pa must be finite, got {p}"
        )));
    }
    if let Some(r) = bile.terminal_ball_um
        && (r.is_nan() || r < spec.voxel_um)
    {
        return Err(invalid(format!(
            "bile.terminal_ball_um ({r}) is below the voxel ({} um)",
            spec.voxel_um
        )));
    }
    Ok(())
}

/// The smallest `cells.rtol` of cells which run in single precision: their states are single
/// precision floats, which hold no tolerance below it.
pub const SINGLE_CELLS_RTOL_MIN: f64 = 1e-4;

/// The voxel engine's relative tolerance of the perfusion: of the pressure system's residual and
/// of the flows' imbalance.
pub const PERFUSION_RTOL: f64 = 1e-10;

/// The voxel engine's tolerance of the diffusion's solve in double precision: `||r|| <= rtol
/// ||b||` (raised where rounding bounds the residual, the engine's `DIFFUSION_RESIDUAL_FLOOR`).
pub const DIFFUSION_RTOL_DOUBLE: f64 = 1e-12;

/// The voxel engine's tolerance of the diffusion's solve in single precision.
pub const DIFFUSION_RTOL_SINGLE: f64 = 1e-6;

/// Checks the `cells.rtol` of a voxel study (no cells: nothing to check) against the precision
/// the cells run in, `precision`: the one the run uses on its device, not the study's
/// `voxel.precision` (the CPU computes in double whatever the study asks). In single it must be
/// at least [`SINGLE_CELLS_RTOL_MIN`]; the default `cells.rtol`, 1e-6, is one for double. A run
/// calls it once it knows its device, before it builds the cells.
pub fn check_cells_precision(study: &Study, precision: Precision) -> Result<(), ContractError> {
    let Some(cells) = &study.cells else {
        return Ok(());
    };
    if precision == Precision::Single && cells.rtol < SINGLE_CELLS_RTOL_MIN {
        return Err(invalid(format!(
            "cells.rtol ({:e}) is below 1e-4, which the cells in single precision cannot hold \
             (the default 1e-6 is one for double): set cells.rtol >= 1e-4, or run in double \
             (voxel.precision double, or the CPU, which computes in double)",
            cells.rtol
        )));
    }
    Ok(())
}

/// Checks the `cells` section of a voxel study (none: nothing to check): species of the cell model
/// linked to fields of the study, any number per phase, each field and each species in one link;
/// at least one link to a field of the blood phase, the fields of the blood phase it links of one
/// porosity, below 1 (the cells' blood compartment is that share of the tissue, the cells'
/// `1 - porosity`); the species of a link to a field of the bile phase lives in
/// `cells.volumes.bile`; `cells.volumes.bile` only with the study's `bile`
/// (the bile's volume is its `fraction` of the tissue); no area tags, a `split_step` of
/// `2 k time.dt` for an integer `k >= 1` (the cells run between two halves of whole transport
/// steps), a curve step ([`Study::curve_dt`]) of a whole multiple of `split_step` (curve times cut
/// no split step). The parameters depend on the scene: numbers on a voxel grid, tables over the
/// zonation on lobules or perfused 1D channels ([`check_voxels`]). The tolerances are positive
/// numbers by [`Study::load`]; their bound in single precision depends on the device
/// ([`check_cells_precision`]). [`check_voxels`] runs it.
pub fn check_voxel_cells(study: &Study) -> Result<(), ContractError> {
    let Some(cells) = &study.cells else {
        return Ok(());
    };
    if cells.volumes.bile.is_some() && study.bile.is_none() {
        return Err(invalid(
            "cells.volumes.bile: the bile's volume is bile.fraction of the tissue, and the study \
             has no bile section"
                .into(),
        ));
    }
    // The links with their fields, in the order of the study.
    let mut linked: Vec<(usize, &SpeciesLink, &FieldSpec)> =
        Vec::with_capacity(cells.species.len());
    for (i, link) in cells.species.iter().enumerate() {
        let Some(field) = study.fields.iter().find(|f| f.id == link.field) else {
            let ids: Vec<&str> = study.fields.iter().map(|f| f.id.as_str()).collect();
            return Err(invalid(format!(
                "cells.species[{i}].field '{0}': the study has no field '{0}', its fields are \
                 [{1}]",
                link.field,
                ids.join(", ")
            )));
        };
        if let Some((j, other, _)) = linked.iter().find(|(_, l, _)| l.field == link.field) {
            return Err(invalid(format!(
                "cells.species[{i}]: field '{}' is linked to '{}' already (cells.species[{j}]): \
                 a field holds one species of the model",
                link.field, other.species
            )));
        }
        if let Some((j, _, _)) = linked.iter().find(|(_, l, _)| l.species == link.species) {
            return Err(invalid(format!(
                "cells.species[{i}]: species '{}' is linked already (cells.species[{j}])",
                link.species
            )));
        }
        linked.push((i, link, field));
    }
    let Some(&(i, _, field)) = linked.iter().find(|(_, _, f)| f.phase == Phase::Blood) else {
        return Err(invalid(
            "cells.species: the cells need a species linked to a field of the blood phase".into(),
        ));
    };
    if let Some((i, link, field)) = linked.iter().find(|(_, _, f)| f.phase == Phase::Bile)
        && cells.volumes.bile.is_none()
    {
        return Err(invalid(format!(
            "cells.species[{i}] '{}': the species of the bile field '{}' lives in \
             cells.volumes.bile, which the study does not give",
            link.species, field.id
        )));
    }
    // The cells have one blood compartment, the porosity's share of the tissue: every field of
    // the blood phase they link gives the same. A porosity which is no number [`check_voxels`]
    // refuses for the field.
    let mut blood = (linked.iter())
        .filter(|(_, _, f)| f.phase == Phase::Blood)
        .filter_map(|&(_, _, f)| match f.porosity {
            Coefficient::Constant(porosity) => Some((f, porosity)),
            _ => None,
        });
    if let Some((a, pa)) = blood.next()
        && let Some((b, pb)) = blood.find(|&(_, p)| p != pa)
    {
        return Err(invalid(format!(
            "cells.species: the cells' blood compartment is one share of the tissue, and the \
             fields of the blood phase they link give two: '{}' porosity {pa}, '{}' porosity \
             {pb}",
            a.id, b.id
        )));
    }
    // The first linked field of the blood phase stands for all of them: their porosities are
    // equal, checked just above, so one below 1 is every one below 1.
    if let Coefficient::Constant(porosity) = field.porosity
        && porosity >= 1.0
    {
        return Err(invalid(format!(
            "field '{}': porosity {porosity} leaves the cells no share of the tissue (1 - \
             porosity): the field the cells take up (cells.species[{i}].field) needs a porosity \
             below 1",
            field.id
        )));
    }
    if cells.areas.is_some() {
        return Err(invalid(
            "cells.areas: a voxel grid has no area tags, every tissue voxel holds a cell".into(),
        ));
    }
    let (s, dt) = (cells.split_step, study.time.dt);
    if !whole_transport_halves(s, dt) {
        return Err(invalid(format!(
            "cells.split_step ({s}) must be an even multiple of time.dt ({dt}): the cells run \
             between two halves of whole transport steps"
        )));
    }
    let curve_dt = study.curve_dt();
    let m = (curve_dt / s).round();
    if !(m >= 1.0 && (curve_dt - m * s).abs() <= 1e-9 * curve_dt) {
        return Err(invalid(format!(
            "voxel.curve_dt ({curve_dt}) must be a whole multiple of cells.split_step ({s}): \
             curve times in between would cut the split steps of the cells, which then run \
             more often (output times alone cut them)"
        )));
    }
    Ok(())
}

impl Study {
    /// The step in s of the time courses of a voxel run's totals: `voxel.curve_dt`, else
    /// `cells.split_step` with cells (curve times at the ends of the split steps), else
    /// [`DEFAULT_CURVE_DT`].
    pub fn curve_dt(&self) -> f64 {
        match (self.voxel.as_ref().and_then(|v| v.curve_dt), &self.cells) {
            (Some(curve_dt), _) => curve_dt,
            (None, Some(cells)) => cells.split_step,
            (None, None) => DEFAULT_CURVE_DT,
        }
    }
}

/// The most curve times of a voxel run's totals, `time.end / voxel.curve_dt` plus the end: a
/// million, some tens of MB of totals per field, where a `curve_dt` far below the transport's
/// step would otherwise make the run hold and take every one of them.
pub const CURVE_TIMES_LIMIT: u64 = 1_000_000;

/// The most regions of `voxel.regions`, `all` aside: a thousand. A CUDA device keeps the voxel
/// box of each region and of `all` in the constant memory of the observation's program, 24
/// bytes each (24 KB at the limit), within the 64 KiB a program has beside its other
/// constants (the fields' porosities, the agents' coefficients and the protocols', about 100
/// bytes per field), which NVRTC refuses past them.
pub const REGIONS_LIMIT: usize = 1000;

/// Checks that `curve_dt` gives at most [`CURVE_TIMES_LIMIT`] curve times over `end`: `k
/// curve_dt` below `end` (by more than `1e-9 curve_dt`, as a run counts them) and `end`.
fn check_curve_times(curve_dt: f64, end: f64) -> Result<(), ContractError> {
    let times = (end / curve_dt - 1e-9).ceil() + 1.0;
    if times > CURVE_TIMES_LIMIT as f64 {
        return Err(invalid(format!(
            "voxel.curve_dt {curve_dt} s gives {times:.3e} curve times of the totals over \
             time.end {end} s, more than {CURVE_TIMES_LIMIT}: make it at least {:e} s",
            end / (CURVE_TIMES_LIMIT - 1) as f64
        )));
    }
    Ok(())
}

/// The coefficients of a field the voxel engine's transport takes ([`voxel_field`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoxelField {
    /// The diffusion coefficient in um^2/s.
    pub diffusion: f64,
    /// The share of the tissue the field lives in: its phase's, the blood's porosity or the
    /// bile's fraction.
    pub porosity: f64,
    /// The phase of the tissue the field lives in.
    pub phase: Phase,
}

/// The coefficients of `field` for the voxel engine's transport, which carries a field in one
/// phase of the tissue, the blood or the bile of the study's `bile`: constant coefficients (no
/// table over a map), a diffusion coefficient finite and `>= 0` (0 for the engine's tests of
/// advection alone, which build their fields by hand; a study refuses 0 as it loads, its fields'
/// [`FieldSpec::diffusion`] `> 0`), no decay and no source (a cell's uptake belongs to the cell
/// models), an initial concentration finite and `>= 0`, and `dirichlet` boundaries alone (no
/// flux). A field of the blood phase has a porosity (the blood's share of the tissue) in `(0,
/// 1]`, with `bile` below `1 - bile.fraction` (the hepatocytes keep a share); a field of the
/// bile phase needs `bile`, whose `fraction` is its share, gives no porosity of its own and no
/// boundary (the bile has no inflow, it leaves at `B_root`). [`check_voxels`] checks each field
/// of a study with it, before a run reads its vessel set.
///
/// Errors: [`ContractError::Invalid`] naming the field and what it holds that the transport does
/// not take.
pub fn voxel_field(field: &FieldSpec, bile: Option<&Bile>) -> Result<VoxelField, ContractError> {
    let id = &field.id;
    if field.phase == Phase::Bile {
        if bile.is_none() {
            return Err(invalid(format!(
                "field '{id}': phase 'bile' needs the study's bile section"
            )));
        }
        if let Some(b) = field.boundaries.first() {
            return Err(invalid(format!(
                "field '{id}': a field of the bile phase has no inflow, its one boundary is the \
                 outflow at B_root: remove boundary '{}'",
                b.tag
            )));
        }
        if field.porosity != Coefficient::Constant(1.0) {
            return Err(invalid(format!(
                "field '{id}': a field of the bile phase lives in bile.fraction of the tissue: \
                 leave out its porosity"
            )));
        }
    }
    let constant = |what: &str, c: &Coefficient| match c {
        Coefficient::Constant(value) => Ok(*value),
        Coefficient::Table(_) => Err(invalid(format!(
            "field '{id}': {what}: the voxel engine takes a constant, not a table over a map"
        ))),
    };
    let diffusion = constant("diffusion", &field.diffusion)?;
    if !(diffusion.is_finite() && diffusion >= 0.0) {
        return Err(invalid(format!(
            "field '{id}': diffusion must be finite and >= 0, got {diffusion}"
        )));
    }
    let porosity = match (field.phase, bile) {
        (Phase::Bile, Some(bile)) => bile.fraction,
        _ => {
            let porosity = constant("porosity", &field.porosity)?;
            if !(porosity.is_finite() && porosity > 0.0 && porosity <= 1.0) {
                return Err(invalid(format!(
                    "field '{id}': porosity, the blood's share of the tissue, must be in (0, 1], \
                     got {porosity}"
                )));
            }
            if let Some(beta) = bile.map(|b| b.fraction)
                && porosity + beta >= 1.0
            {
                return Err(invalid(format!(
                    "field '{id}': porosity {porosity} and bile.fraction {beta} leave the \
                     hepatocytes no share of the tissue: porosity + fraction must be below 1"
                )));
            }
            porosity
        }
    };
    for (what, c) in [("decay", &field.decay), ("source", &field.source)] {
        let value = constant(what, c)?;
        if value != 0.0 {
            return Err(invalid(format!(
                "field '{id}': {what} {value}: the voxel transport carries the field without a \
                 {what}, its cells belong to the cell models"
            )));
        }
    }
    let initial = field.initial;
    if !(initial.is_finite() && initial >= 0.0) {
        return Err(invalid(format!(
            "field '{id}': initial must be finite and >= 0, got {initial}"
        )));
    }
    if let Some(b) =
        (field.boundaries.iter()).find(|b| matches!(b.condition, Condition::Flux { .. }))
    {
        return Err(invalid(format!(
            "field '{id}': boundary '{}': the voxel engine takes a concentration at an inflow tag \
             (dirichlet), not a flux",
            b.tag
        )));
    }
    Ok(VoxelField {
        diffusion,
        porosity,
        phase: field.phase,
    })
}

/// Checks a study's `perfusion` against the voxel grid `spec`: what the voxel engine runs, from
/// the study and the scene alone. [`check_voxels`] runs it, and so does the assembly of the
/// perfusion problem, which may be called without.
///
/// - The pressure tags are those of the terminal mode ([`VoxelTerminals::tags`]), with the
///   pressures of [`VoxelTerminals::required_pressures`].
/// - The tissue is isotropic and uniform: a constant `k_across` and no `k_along` or `direction`
///   (no permeability by map), the permeability and the viscosity finite and > 0.
/// - Terminal conductances (`terminal_conductance_total_um3_per_s_pa`) only with trees: the beads
///   hold their terminals at their pressures, without wells to put a conductance in series with.
/// - With trees, a terminal ball (`mesh.terminal_ball_um`) of at least a voxel: a well spreads
///   over a ball of voxels.
pub fn check_voxel_perfusion(spec: &VoxelSpec, perfusion: &Perfusion) -> Result<(), ContractError> {
    let mode = spec.terminals;
    let tags = mode.tags();
    for b in &perfusion.boundaries {
        if !tags.contains(&b.tag.as_str()) {
            return Err(invalid(format!(
                "perfusion.boundaries: '{}' is no tag of a voxels scene with mesh.terminals \
                 \"{}\", whose tags are [{}]",
                b.tag,
                mode.name(),
                tags.join(", ")
            )));
        }
    }
    for tag in mode.required_pressures() {
        if !perfusion.boundaries.iter().any(|b| b.tag == *tag) {
            return Err(invalid(format!(
                "perfusion.boundaries: mesh.terminals \"{}\" needs the pressure of '{tag}'",
                mode.name()
            )));
        }
    }
    check_isotropic(perfusion)?;
    match mode {
        VoxelTerminals::Beads => {
            if !perfusion.terminal_conductance_total_um3_per_s_pa.is_empty() {
                return Err(invalid(
                    "perfusion.terminal_conductance_total_um3_per_s_pa: mesh.terminals \"beads\" holds \
                     its terminals at the beads' pressures, without wells for a conductance in \
                     series with; it is read in the trees mode alone"
                        .into(),
                ));
            }
        }
        VoxelTerminals::Trees => {
            if let Some(ball_um) = spec.terminal_ball_um
                && ball_um < spec.voxel_um
            {
                return Err(invalid(format!(
                    "mesh.terminal_ball_um {ball_um} um is smaller than mesh.voxel_um {} um: a \
                     terminal's well spreads over a ball of voxels, so the ball spans at least a \
                     voxel",
                    spec.voxel_um
                )));
            }
        }
    }
    Ok(())
}

/// The permeability of the voxel engine's perfusion: isotropic and uniform, a constant `k_across`
/// and no `k_along` or `direction` (no permeability by map), the permeability and the viscosity
/// finite and > 0.
pub(crate) fn check_isotropic(perfusion: &Perfusion) -> Result<(), ContractError> {
    let Coefficient::Constant(k) = perfusion.k_across else {
        return Err(invalid(
            "perfusion.k_across: the voxel engine takes a constant permeability, not a table \
             over a map"
                .into(),
        ));
    };
    if perfusion.direction.is_some() {
        return Err(invalid(
            "perfusion.direction: the voxel engine takes an isotropic permeability, k_across, \
             and no flow direction"
                .into(),
        ));
    }
    if perfusion.k_along.is_some() {
        return Err(invalid(
            "perfusion.k_along: the voxel engine takes an isotropic permeability, k_across, and \
             no permeability along a flow direction"
                .into(),
        ));
    }
    for (what, value) in [
        ("perfusion.k_across", k),
        ("perfusion.viscosity", perfusion.viscosity),
    ] {
        if !(value.is_finite() && value > 0.0) {
            return Err(invalid(format!(
                "{what} must be finite and > 0, got {value}"
            )));
        }
    }
    Ok(())
}

/// Whether the study file `study_path` runs on the voxel engine: it has a `voxel` section (not
/// `null`), or it names a scene of `mesh.format` `voxels`; else the finite elements run it.
///
/// It reads the raw JSON of the study and of its scene and validates neither, so a voxel study
/// with any mistake still goes to the voxel engine, whose loading reports it; the study's
/// `scene` resolves against the study's directory as [`Study::load`] resolves it. A study or
/// scene that cannot be read, is no JSON or names no scene, and has no `voxel` section, is no
/// voxel study: the finite elements' loading reports what is wrong with it.
pub fn runs_on_voxels(study_path: &Path) -> bool {
    let Ok(study) = crate::read_json(study_path) else {
        return false;
    };
    if study.get("voxel").is_some_and(|v| !v.is_null()) {
        return true;
    }
    let Some(scene) = study.get("scene").and_then(|s| s.as_str()) else {
        return false;
    };
    let scene = crate::resolve(&crate::base_dir(study_path), Path::new(scene));
    crate::read_json(&scene).is_ok_and(|scene| {
        matches!(
            scene["mesh"]["format"].as_str(),
            Some("voxels" | "avascular")
        )
    })
}

/// Checks a study against its scene for the finite elements: they run no voxel grid and no bile
/// phase (`bile`, a field of the bile phase, `cells.volumes.bile`), and the options of the voxel
/// engine mean nothing to them.
pub fn check_fem(study: &Study, scene: &Scene) -> Result<(), ContractError> {
    if matches!(&scene.mesh, MeshSource::Lobules(spec) if spec.axial().layers.is_some()) {
        return Err(invalid(
            "mesh.axial.layers requires the voxel engine".into(),
        ));
    }
    if let MeshSource::Avascular { .. } = scene.mesh {
        return Err(invalid(
            "mesh.format avascular requires the voxel engine".into(),
        ));
    }
    if let MeshSource::Voxels(_) = scene.mesh {
        return Err(invalid(
            "mesh.format voxels is a voxel grid, which the voxel engine runs, not the finite \
             elements"
                .into(),
        ));
    }
    if study.voxel.is_some() {
        return Err(invalid(format!(
            "the study's voxel options are for the voxel engine, and its scene is mesh.format \
             {}, which the finite elements run: leave voxel out",
            format_name(&scene.mesh)
        )));
    }
    if study.bile.is_some() {
        return Err(invalid(
            "bile: the finite elements have no bile phase".into(),
        ));
    }
    if let Some(f) = study.fields.iter().find(|f| f.phase == Phase::Bile) {
        return Err(invalid(format!(
            "field '{}': the finite elements have no bile phase",
            f.id
        )));
    }
    if study
        .cells
        .as_ref()
        .is_some_and(|c| c.volumes.voxel.is_some())
    {
        return Err(invalid(
            "cells.volumes.voxel requires the voxel engine".into(),
        ));
    }
    if study
        .cells
        .as_ref()
        .is_some_and(|c| c.volumes.bile.is_some())
    {
        return Err(invalid(
            "cells.volumes.bile: the finite elements have no bile phase".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fields and times of a study the options are checked against.
    fn study() -> (Vec<FieldSpec>, TimeSpec) {
        let text = include_str!("../../../testdata/contracts/study-minimal.json");
        let study: Study = serde_json::from_str(text).unwrap();
        (study.fields, study.time)
    }

    #[test]
    fn an_inflow_concentration_or_time_that_is_not_finite_is_refused() {
        let (fields, time) = study();
        let field = fields[0].id.clone();
        for point in [[0.0, f64::INFINITY], [0.0, f64::NAN], [f64::NAN, 0.5]] {
            let options = VoxelOptions {
                inflow: vec![Inflow {
                    tag: "A_root".into(),
                    field: field.clone(),
                    points: vec![point],
                }],
                ..VoxelOptions::default()
            };
            let error = options
                .validate(&fields, &time, None)
                .unwrap_err()
                .to_string();
            assert!(error.contains("voxel.inflow[0]"), "{point:?}: {error}");
            assert!(error.contains("finite"), "{point:?}: {error}");
        }
    }

    /// The error of the options' checks for MRI and CT protocols with one agent each, after
    /// `change`; the options are built as structs, as JSON cannot carry a NaN or an infinity.
    fn observation_err(change: impl FnOnce(&mut VoxelOptions)) -> String {
        let (fields, time) = study();
        let field = fields[0].id.clone();
        let mut options = VoxelOptions {
            mri: Some(MriProtocol {
                field_t: Some(3.0),
                agents: vec![MriAgent {
                    field: field.clone(),
                    cell_species: None,
                    r1: Shares::default(),
                    r2s: Shares::default(),
                }],
                ..MriProtocol::default()
            }),
            ct: Some(CtProtocol {
                hu0: 40.0,
                agents: vec![CtAgent {
                    field,
                    cell_species: None,
                    k: [1.0; 3],
                }],
            }),
            ..VoxelOptions::default()
        };
        options.validate(&fields, &time, None).unwrap();
        change(&mut options);
        options
            .validate(&fields, &time, None)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_sequence_number_which_is_not_finite_is_refused_naming_its_key() {
        for bad in [f64::NAN, f64::INFINITY] {
            type Set = fn(&mut MriProtocol, f64);
            let setters: [(&str, Set); 5] = [
                ("tr_s", |m, v| m.tr_s = v),
                ("te_s", |m, v| m.te_s = v),
                ("t1_s", |m, v| m.t1_s = v),
                ("t2s_s", |m, v| m.t2s_s = v),
                ("m0", |m, v| m.m0 = v),
            ];
            for (key, set) in setters {
                let error = observation_err(|o| set(o.mri.as_mut().unwrap(), bad));
                assert!(
                    error.contains(&format!("voxel.mri.{key} must be finite and > 0")),
                    "{key} {bad}: {error}"
                );
            }
            let error = observation_err(|o| o.mri.as_mut().unwrap().flip_deg = bad);
            assert!(
                error.contains("voxel.mri.flip_deg must be in (0, 180)"),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn a_relaxivity_which_is_not_finite_is_refused_naming_its_key() {
        for bad in [f64::NAN, f64::INFINITY] {
            let error = observation_err(|o| o.mri.as_mut().unwrap().agents[0].r1.lumen = Some(bad));
            assert!(
                error.contains("voxel.mri.agents[0].r1 must be finite"),
                "{error}"
            );
            let error =
                observation_err(|o| o.mri.as_mut().unwrap().agents[0].r2s.cells = Some(bad));
            assert!(
                error.contains("voxel.mri.agents[0].r2s must be finite"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_ct_number_which_is_not_finite_is_refused_naming_its_key() {
        for bad in [f64::NAN, f64::NEG_INFINITY] {
            let error = observation_err(|o| o.ct.as_mut().unwrap().hu0 = bad);
            assert!(error.contains("voxel.ct.hu0 must be finite"), "{error}");
            let error = observation_err(|o| o.ct.as_mut().unwrap().agents[0].k[2] = bad);
            assert!(
                error.contains("voxel.ct.agents[0].k must be finite"),
                "{error}"
            );
        }
    }
}
