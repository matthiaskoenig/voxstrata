/// The errors of the geometry crate. Every message names the offending file, column, unit or
/// source id, so a failed import says what to fix in which input.
#[derive(Debug, thiserror::Error)]
pub enum GeometryError {}
