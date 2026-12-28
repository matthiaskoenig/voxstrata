use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum SolverError {
    /// Inconsistent input (sizes, indices, groups, options).
    InvalidInput(String),
    /// The step size control needs more than `max_steps` steps within one time step `dt`.
    TooManySteps { t: f64, max_steps: usize },
    /// The state is not finite any more.
    NotFinite { t: f64 },
    /// Stopped by the caller (progress callback).
    Cancelled,
}

impl fmt::Display for SolverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => write!(f, "invalid input: {message}"),
            Self::TooManySteps { t, max_steps } => {
                write!(
                    f,
                    "more than max_steps = {max_steps} steps in one time step, at t = {t} min"
                )
            }
            Self::NotFinite { t } => write!(f, "the solution is not finite at t = {t} min"),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for SolverError {}
