/// The errors of the geometry crate. Every message names the offending file, column, unit or
/// source id, so a failed import says what to fix in which input.
#[derive(Debug, thiserror::Error)]
pub enum GeometryError {
    /// A unit string the table does not hold. The table is closed: a unit it does not know is
    /// refused, never guessed.
    #[error("unknown unit '{0}'")]
    UnknownUnit(String),
}
