//! The phase catalog of voxstrata-models: the material phases a module places in a tissue (blood,
//! interstitial fluid, cells, ...), each with its description, its colour and how its volume is
//! accounted for, and the properties a phase may carry. `data/phase_catalog.json` is a verbatim
//! copy of `voxstrata_models/data/phase_catalog.json`; [`PhaseKey`] names its phases.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The catalog, the JSON of `voxstrata_models/data/phase_catalog.json`.
pub const PHASE_CATALOG: &str = include_str!("../data/phase_catalog.json");

/// `catalog_version` of [`PHASE_CATALOG`].
pub const PHASE_CATALOG_VERSION: u32 = 1;

/// A phase of the catalog, by its key.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKey {
    Blood,
    Plasma,
    InterstitialFluid,
    Lymph,
    Bile,
    Cell,
    Lipid,
    NecroticMaterial,
    ExtracellularMatrix,
    ScarMatrix,
    TubularFluid,
}

impl PhaseKey {
    /// Every phase, in the order of the catalog.
    pub const ALL: [PhaseKey; 11] = [
        PhaseKey::Blood,
        PhaseKey::Plasma,
        PhaseKey::InterstitialFluid,
        PhaseKey::Lymph,
        PhaseKey::Bile,
        PhaseKey::Cell,
        PhaseKey::Lipid,
        PhaseKey::NecroticMaterial,
        PhaseKey::ExtracellularMatrix,
        PhaseKey::ScarMatrix,
        PhaseKey::TubularFluid,
    ];

    /// The key of the phase in the catalog.
    pub fn as_str(&self) -> &'static str {
        match self {
            PhaseKey::Blood => "blood",
            PhaseKey::Plasma => "plasma",
            PhaseKey::InterstitialFluid => "interstitial_fluid",
            PhaseKey::Lymph => "lymph",
            PhaseKey::Bile => "bile",
            PhaseKey::Cell => "cell",
            PhaseKey::Lipid => "lipid",
            PhaseKey::NecroticMaterial => "necrotic_material",
            PhaseKey::ExtracellularMatrix => "extracellular_matrix",
            PhaseKey::ScarMatrix => "scar_matrix",
            PhaseKey::TubularFluid => "tubular_fluid",
        }
    }
}
