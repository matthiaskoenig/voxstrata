//! Transport of substances in vascular trees as 0D compartment equations: every vessel edge a
//! well-mixed compartment, the trees joined by a terminal part. The model is that of
//! VascularTrees.jl (`src/models`, `src/simulation/solver`), which this crate began as the
//! solver of.
//!
//! - [`tree`]: equations of one vascular tree, and of the terminal part, in flow order;
//! - [`radau`]: the method, as a fixed operator of every edge and step size;
//! - [`control`]: the steps of a time step;
//! - [`integrator`]: a tree with its state and the amounts which entered and left it;
//! - [`system`]: the trees and the terminal part as one system;
//! - [`terminal`]: the terminal part of a coupling by time steps, behind the trait
//!   [`terminal::TerminalPart`];
//! - [`simulation`]: the coupling of the subsystems by time steps and adaptive saving;
//! - [`dose`]: input function of the inflow trees.

pub mod control;
pub mod dose;
pub mod error;
pub mod integrator;
pub mod radau;
pub mod simulation;
pub mod system;
pub mod terminal;
pub mod tree;

pub use control::SolverOptions;
pub use dose::Dose;
pub use error::SolverError;
pub use integrator::{Amounts, TreeIntegrator};
pub use radau::Scheme;
pub use simulation::{
    Exchange, SaveOptions, Solution, TimeGrid, simulate_coupled, simulate_independent,
};
pub use system::System;
pub use terminal::{SinusoidTerminals, TerminalPart};
pub use tree::{Network, Tree, TreeData};
